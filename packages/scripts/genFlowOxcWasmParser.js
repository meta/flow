/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @format
 */

'use strict';

const fs = require('fs');
const path = require('path');

const inputPath = process.argv[2];
if (!inputPath) {
  throw new Error('Usage: genFlowOxcWasmParser.js <input.wasm> [output.js]');
}

const outputFile = process.argv[3]
  ? path.resolve(process.argv[3])
  : path.resolve(__dirname, '../flow-parser/dist/FlowOxcParserWASM.js');

const HEADER = `/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

`;

const wasmBase64 = fs.readFileSync(inputPath).toString('base64');
const fileContents = `${HEADER}module.exports = ${JSON.stringify(wasmBase64)};\n`;

fs.mkdirSync(path.dirname(outputFile), {recursive: true});
fs.writeFileSync(outputFile, fileContents);
