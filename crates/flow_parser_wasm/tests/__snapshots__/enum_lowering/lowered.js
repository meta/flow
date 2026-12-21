/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */
const SymbolE = require("flow-enums-runtime")(
  {
    A: Symbol("A"),
    B: Symbol("B"),
  },
);
const MirroredE = require("flow-enums-runtime").Mirrored(["C", "D"]);
export default MirroredE;
