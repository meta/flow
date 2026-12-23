/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type { Token, TokenType } from '../generated/ast';
import type { RawTransferData } from '../generated/rawTransfer';
import {
  ABI_VERSION,
  METADATA_COMPONENT_SPANS_LEN_32,
  METADATA_COMPONENT_SPANS_OFFSET_32,
  METADATA_DATA_OFFSET_32,
  METADATA_FATAL_ERROR_OFFSET,
  METADATA_HAS_NON_ASCII_OFFSET,
  METADATA_HOOK_SPANS_LEN_32,
  METADATA_HOOK_SPANS_OFFSET_32,
  METADATA_IS_FLOW_OFFSET,
  METADATA_IS_TS_OFFSET,
  METADATA_SOURCE_LEN_32,
  METADATA_SOURCE_OFFSET_32,
  METADATA_TOKENS_LEN_32,
  METADATA_TOKENS_OFFSET_32,
  TOKEN_SIZE,
  TOKEN_TYPES,
} from '../generated/constants';

export interface InternalParseOptions {
  allowReturnOutsideFunction?: boolean;
  astType?: 'js' | 'ts';
  babelLower?: boolean;
  codeframes?: boolean;
  customEnumRuntime?: boolean;
  flow?: 'all' | 'detect' | 'require-pragma';
  lang?: 'js' | 'jsx' | 'ts' | 'tsx' | 'dts' | 'flow';
  lowerEnums?: boolean;
  preserveParens?: boolean;
  react19?: boolean;
  sourceType?: 'script' | 'module' | 'commonjs' | 'unambiguous';
  tokens?: boolean;
}

export interface RawParseResult {
  data: RawTransferData;
  tokens: Array<Token> | null;
  componentSpans: Set<string> | null;
  hookSpans: Set<string> | null;
  isTs: boolean;
  isFlow: boolean;
  fatalError: boolean;
}

interface WasmExports {
  memory: WebAssembly.Memory;
  abi_version(): number;
  alloc_source(len: number): number;
  alloc_filename(len: number): number;
  reset_allocator(): void;
  parse_raw(
    sourceLen: number,
    filenameLen: number,
    flags: number,
    langAndMode: number,
  ): number;
}

type DeserializerFn = (
  u8: Uint8Array,
  i32: Int32Array,
  f64: Float64Array,
  dataPos: number,
  sourceTextInput: string,
  srcStart: number,
  srcByteLen: number,
  hasNonAscii: boolean,
) => RawTransferData;

const hasBuffer = typeof Buffer === 'function';
const textEncoder: TextEncoder | null = hasBuffer ? null : new TextEncoder();

// Eagerly load the inline base64 WASM bundle (matching `FlowParserWASM.js`),
// so `parse()` never calls `fs.readFileSync` and works when callers mock `fs`.
let inlineWasmBase64: string | null = null;
try {
  const loaded = require('../../FlowOxcParserWASM.js') as unknown;
  if (typeof loaded === 'string' && loaded.length > 0) {
    inlineWasmBase64 = loaded;
  }
} catch {
  // Inline bundle may be absent when running with an explicit `.wasm` path.
}

function decodeBase64(base64: string): Uint8Array {
  if (hasBuffer) {
    return Buffer.from(base64, 'base64');
  }
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

// Eagerly load the specialized range deserializers (`ts` vs `js`) so `parse()`
// never triggers `require()` / `fs.readFileSync` when callers mock `fs`.
const tsDeserializer = (
  require('../generated/deserialize_ts_range.js') as { deserialize: DeserializerFn }
).deserialize;
const jsDeserializer = (
  require('../generated/deserialize_js_range.js') as { deserialize: DeserializerFn }
).deserialize;

function getDeserializer(isTs: boolean): DeserializerFn {
  return isTs ? tsDeserializer : jsDeserializer;
}

let compiledModule: WebAssembly.Module | null = null;
let wasmExports: WasmExports | null = null;
let cachedBuffer: ArrayBuffer | null = null;
let cachedU8: Uint8Array | null = null;
let cachedI32: Int32Array | null = null;
let cachedF64: Float64Array | null = null;

function refreshViews(): void {
  if (wasmExports === null) {
    throw new Error('WASM instance not initialized');
  }
  const buf = wasmExports.memory.buffer;
  if (buf !== cachedBuffer) {
    cachedBuffer = buf;
    cachedU8 = new Uint8Array(buf);
    cachedI32 = new Int32Array(buf);
    cachedF64 = new Float64Array(buf);
  }
}

function readWasmBytesFromFs(wasmPath?: string): Uint8Array {
  const fs = require('fs') as typeof import('fs');
  const path = require('path') as typeof import('path');
  const resolved =
    typeof wasmPath === 'string'
      ? wasmPath
      : process.env.FLOW_OXC_PARSER_WASM_PATH ||
        path.join(__dirname, '..', '..', 'flow_oxc_parser.wasm');
  return fs.readFileSync(resolved);
}

function toWasmBytes(
  wasmInput?: string | Uint8Array | ArrayBuffer | ArrayBufferView,
): Uint8Array {
  if (wasmInput instanceof Uint8Array) {
    return wasmInput;
  }
  if (ArrayBuffer.isView(wasmInput)) {
    return new Uint8Array(wasmInput.buffer, wasmInput.byteOffset, wasmInput.byteLength);
  }
  if (wasmInput instanceof ArrayBuffer) {
    return new Uint8Array(wasmInput);
  }
  if (typeof wasmInput === 'string' || process.env.FLOW_OXC_PARSER_WASM_PATH) {
    return readWasmBytesFromFs(wasmInput);
  }
  if (inlineWasmBase64 !== null) {
    return decodeBase64(inlineWasmBase64);
  }
  return readWasmBytesFromFs();
}

function installInstance(mod: WebAssembly.Module, instance: WebAssembly.Instance): void {
  const exports = instance.exports as unknown as WasmExports;
  const version = exports.abi_version() >>> 0;
  if (version !== ABI_VERSION) {
    throw new Error(
      `flow-parser/oxc-based ABI mismatch: JS expects ${ABI_VERSION}, WASM exports ${version}`,
    );
  }
  compiledModule = mod;
  wasmExports = exports;
  cachedBuffer = null;
  refreshViews();
}

function recoverFromWasmTrap(): void {
  wasmExports = null;
  cachedBuffer = null;
  cachedU8 = null;
  cachedI32 = null;
  cachedF64 = null;
  if (compiledModule !== null) {
    try {
      installInstance(compiledModule, new WebAssembly.Instance(compiledModule, {}));
    } catch {
      // Leave wasmExports null so ensureInitialized() retries on the next call.
    }
  }
}

export function initSync(
  wasmInput?: string | Uint8Array | ArrayBuffer | ArrayBufferView,
): void {
  if (wasmExports !== null && wasmInput === undefined) {
    return;
  }
  if (wasmInput === undefined && compiledModule !== null) {
    installInstance(compiledModule, new WebAssembly.Instance(compiledModule, {}));
    return;
  }
  const bytes = toWasmBytes(wasmInput);
  const mod = new WebAssembly.Module(bytes);
  const instance = new WebAssembly.Instance(mod, {});
  installInstance(mod, instance);
}

function ensureInitialized(): WasmExports {
  if (wasmExports === null) {
    initSync();
  }
  if (wasmExports === null) {
    throw new Error('Failed to initialize flow_oxc_parser.wasm');
  }
  return wasmExports;
}

function writeUtf8(str: string, allocFn: (len: number) => number): number {
  if (str.length === 0) {
    return 0;
  }
  const maxBytes = str.length * 3;
  const ptr = allocFn(maxBytes) >>> 0;
  refreshViews();
  if (hasBuffer && cachedBuffer !== null) {
    return Buffer.from(cachedBuffer, ptr, maxBytes).write(str, 0, maxBytes, 'utf8');
  }
  if (textEncoder !== null && cachedU8 !== null) {
    const { written } = textEncoder.encodeInto(str, cachedU8.subarray(ptr, ptr + maxBytes));
    return written ?? 0;
  }
  throw new Error('No UTF-8 encoder available');
}

const FLAG_PRESERVE_PARENS = 1 << 0;
const FLAG_ALLOW_RETURN_OUTSIDE_FUNCTION = 1 << 1;
const FLAG_TOKENS = 1 << 2;
const FLAG_CODEFRAMES = 1 << 3;
const FLAG_AST_TYPE_JS = 1 << 4;
const FLAG_AST_TYPE_TS = 1 << 5;
const FLAG_BABEL_LOWER = 1 << 6;
const FLAG_REACT_19 = 1 << 7;
const FLAG_LOWER_ENUMS = 1 << 8;
const FLAG_CUSTOM_ENUM_RUNTIME = 1 << 9;

const LANG_CODES: Record<string, number> = {
  js: 1,
  jsx: 2,
  ts: 3,
  tsx: 4,
  dts: 5,
  flow: 6,
};

const SOURCE_TYPE_CODES: Record<string, number> = {
  script: 1,
  module: 2,
  commonjs: 3,
  unambiguous: 4,
};

const FLOW_MODE_CODES: Record<string, number> = {
  all: 1,
  detect: 2,
  'require-pragma': 3,
};

function encodeOptions(options: InternalParseOptions): {
  flags: number;
  langAndMode: number;
} {
  let flags = 0;
  if (options.preserveParens === true) {
    flags |= FLAG_PRESERVE_PARENS;
  }
  if (options.allowReturnOutsideFunction === true) {
    flags |= FLAG_ALLOW_RETURN_OUTSIDE_FUNCTION;
  }
  if (options.tokens === true) {
    flags |= FLAG_TOKENS;
  }
  if (options.codeframes === true) {
    flags |= FLAG_CODEFRAMES;
  }
  if (options.astType === 'js') {
    flags |= FLAG_AST_TYPE_JS;
  } else if (options.astType === 'ts') {
    flags |= FLAG_AST_TYPE_TS;
  }
  if (options.babelLower === true) {
    flags |= FLAG_BABEL_LOWER;
  }
  if (options.react19 === true) {
    flags |= FLAG_REACT_19;
  }
  if (options.lowerEnums === true) {
    flags |= FLAG_LOWER_ENUMS;
  }
  if (options.customEnumRuntime === true) {
    flags |= FLAG_CUSTOM_ENUM_RUNTIME;
  }

  let langAndMode = 0;
  if (options.lang != null) {
    const code = LANG_CODES[options.lang];
    if (code !== undefined) {
      langAndMode |= code;
    }
  }
  if (options.sourceType != null) {
    const code = SOURCE_TYPE_CODES[options.sourceType];
    if (code !== undefined) {
      langAndMode |= code << 4;
    }
  }
  if (options.flow != null) {
    const code = FLOW_MODE_CODES[options.flow];
    if (code !== undefined) {
      langAndMode |= code << 8;
    }
  }

  return { flags, langAndMode };
}

function unescapeIdentifier(name: string): string {
  return name.replace(
    /\\u(?:\{([0-9a-fA-F]+)\}|([0-9a-fA-F]{4}))/g,
    (_: string, hex1: string | undefined, hex2: string | undefined) =>
      String.fromCodePoint(parseInt(hex1 ?? hex2 ?? '0', 16)),
  );
}

const EMPTY_LOC = {
  source: null,
  start: { line: 1, column: 0 },
  end: { line: 1, column: 0 },
};

function deserializeTokens(
  u8: Uint8Array,
  i32: Int32Array,
  tokensOffset: number,
  tokensLen: number,
  sourceText: string,
): Array<Token> {
  const tokens: Array<Token> = new Array(tokensLen);
  let pos = tokensOffset >>> 0;
  for (let i = 0; i < tokensLen; i++) {
    const pos32 = pos >>> 2;
    const start = i32[pos32] >>> 0;
    const end = i32[pos32 + 1] >>> 0;
    const kind = u8[pos + 8];
    const escaped = u8[pos + 9];
    let value = sourceText.slice(start, end);
    if (kind <= 2 && escaped !== 0) {
      value = unescapeIdentifier(value);
    }
    if (kind === 9) {
      const slash = value.lastIndexOf('/');
      tokens[i] = {
        type: 'RegularExpression',
        value,
        regex: {
          pattern: value.slice(1, slash),
          flags: value.slice(slash + 1),
        },
        start,
        end,
        range: [start, end],
        loc: EMPTY_LOC,
      };
    } else {
      const tokenType = (kind === 2 ? 'Identifier' : TOKEN_TYPES[kind]) as TokenType;
      tokens[i] = {
        type: tokenType,
        value,
        start,
        end,
        range: [start, end],
        loc: EMPTY_LOC,
      };
    }
    pos += TOKEN_SIZE;
  }
  return tokens;
}

function deserializeSpanSet(
  i32: Int32Array,
  spansOffset: number,
  spansLen: number,
): Set<string> | null {
  if (spansLen === 0 || spansOffset === 0) {
    return null;
  }
  const set = new Set<string>();
  let pos32 = spansOffset >>> 2;
  for (let i = 0; i < spansLen; i++) {
    const start = i32[pos32] >>> 0;
    const end = i32[pos32 + 1] >>> 0;
    set.add(`${start}:${end}`);
    pos32 += 2;
  }
  return set;
}

export function parseRawInternal(
  filename: string,
  sourceText: string,
  options: InternalParseOptions,
): RawParseResult {
  const exports = ensureInitialized();

  const { flags, langAndMode } = encodeOptions(options);
  let metaPtr: number;
  try {
    const sourceByteLen = writeUtf8(sourceText, exports.alloc_source);
    const filenameByteLen = filename ? writeUtf8(filename, exports.alloc_filename) : 0;
    metaPtr = exports.parse_raw(sourceByteLen, filenameByteLen, flags, langAndMode) >>> 0;
  } catch (err: unknown) {
    recoverFromWasmTrap();
    throw err;
  }
  refreshViews();

  const u8 = cachedU8!;
  const i32 = cachedI32!;
  const f64 = cachedF64!;

  const meta32 = metaPtr >>> 2;
  const dataOffset = i32[meta32 + METADATA_DATA_OFFSET_32] >>> 0;
  if (dataOffset === 0) {
    throw new SyntaxError('Invalid UTF-8 source text');
  }

  const sourceOffset = i32[meta32 + METADATA_SOURCE_OFFSET_32] >>> 0;
  const sourceLen = i32[meta32 + METADATA_SOURCE_LEN_32] >>> 0;
  const tokensOffset = i32[meta32 + METADATA_TOKENS_OFFSET_32] >>> 0;
  const tokensLen = i32[meta32 + METADATA_TOKENS_LEN_32] >>> 0;
  const isTs = u8[metaPtr + METADATA_IS_TS_OFFSET] !== 0;
  const isFlow = u8[metaPtr + METADATA_IS_FLOW_OFFSET] !== 0;
  const fatalError = u8[metaPtr + METADATA_FATAL_ERROR_OFFSET] !== 0;
  const hasNonAscii = u8[metaPtr + METADATA_HAS_NON_ASCII_OFFSET] !== 0;
  const componentSpansOffset = i32[meta32 + METADATA_COMPONENT_SPANS_OFFSET_32] >>> 0;
  const componentSpansLen = i32[meta32 + METADATA_COMPONENT_SPANS_LEN_32] >>> 0;
  const hookSpansOffset = i32[meta32 + METADATA_HOOK_SPANS_OFFSET_32] >>> 0;
  const hookSpansLen = i32[meta32 + METADATA_HOOK_SPANS_LEN_32] >>> 0;

  const deser = getDeserializer(isTs);
  const data = deser(
    u8,
    i32,
    f64,
    dataOffset,
    sourceText,
    sourceOffset,
    sourceLen,
    hasNonAscii,
  );

  const tokens =
    options.tokens === true
      ? deserializeTokens(u8, i32, tokensOffset, tokensLen, sourceText)
      : null;

  const componentSpans = deserializeSpanSet(i32, componentSpansOffset, componentSpansLen);
  const hookSpans = deserializeSpanSet(i32, hookSpansOffset, hookSpansLen);

  return {
    data,
    tokens,
    componentSpans,
    hookSpans,
    isTs,
    isFlow,
    fatalError,
  };
}

export function resetAllocator(): void {
  if (wasmExports !== null) {
    try {
      wasmExports.reset_allocator();
    } catch (err: unknown) {
      recoverFromWasmTrap();
      throw err;
    }
  }
}
