/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

type arguments = string;

function withType() {
  const a: IArguments = arguments; // ok
  const s: arguments = 'ok'; // ok
  const n: arguments = 123; // error: number ~> string
  arguments.forEach(() => {}); // error: prop-missing
}
