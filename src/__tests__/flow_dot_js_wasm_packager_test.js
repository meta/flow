/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @format
 */

'use strict';

const assert = require('node:assert/strict');
const {spawnSync} = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {test} = require('node:test');
const vm = require('node:vm');

const packager = process.argv[2];
// A real WASM module whose exported add() returns 42; no compiler is needed.
const wasm = Buffer.from(
  '0061736d010000000105016000017f030201000707010361646400000a06010400412a0b',
  'hex',
);

function packageModule(t, rawJs, binary = wasm) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'flow-wasm-packager-'));
  t.after(() => fs.rmSync(dir, {recursive: true, force: true}));
  const raw = path.join(dir, 'raw.js');
  const output = path.join(dir, 'packed.js');
  const post = path.join(dir, 'post.js');
  fs.writeFileSync(raw, rawJs);
  fs.writeFileSync(path.join(dir, 'raw.wasm'), binary);
  fs.writeFileSync(post, '');
  const result = spawnSync(process.execPath, [packager, raw, output, post]);
  assert.equal(result.status, 0, result.stderr.toString());
  return fs.readFileSync(output, 'utf8');
}

for (const browser of [false, true]) {
  for (const callback of [false, true]) {
    test(`${browser ? 'browser' : 'Node'} ${callback ? 'callback' : 'promise'} instantiation`, async t => {
      const js = packageModule(
        t,
        `
function instantiateAsync() { throw new Error('Unexpected sidecar fetch'); }
module.exports = ${
          callback
            ? `new Promise(resolve => {
  instantiateAsync(null, 'missing.wasm', {}, result => {
    resolve(result.instance.exports.add());
  });
})`
            : `(async () => {
  var result = await instantiateAsync(null, 'missing.wasm', {});
  return result.instance.exports.add();
})()`
        };
`,
      );
      const context = {
        module: {exports: {}},
        WebAssembly,
        setTimeout,
        ...(browser
          ? {atob, DecompressionStream, Blob, Response}
          : {require, Buffer}),
      };
      vm.runInNewContext(js, context);
      assert.equal(await context.module.exports, 42);
    });
  }
}

test('promise instantiation propagates invalid WASM', async t => {
  const js = packageModule(
    t,
    `
function instantiateAsync() { throw new Error('Unexpected sidecar fetch'); }
module.exports = instantiateAsync(null, 'missing.wasm', {});
`,
    Buffer.from('invalid wasm'),
  );
  const context = {
    module: {exports: {}},
    WebAssembly,
    setTimeout,
    require,
    Buffer,
  };
  vm.runInNewContext(js, context);
  await assert.rejects(context.module.exports, WebAssembly.CompileError);
});
