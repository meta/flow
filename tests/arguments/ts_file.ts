/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const top = arguments; // error: cannot-resolve-name

function fn() {
  const a: IArguments = arguments; // ok
  arguments.forEach(() => {}); // error: prop-missing
  type T = typeof arguments;
  const t: T = arguments; // ok
  let bad: arguments; // error: cannot-resolve-name

  class C {
    x: unknown = arguments; // error: illegal-arguments
    y: () => unknown = () => arguments; // error: illegal-arguments
    z: () => IArguments = function () {
      return arguments; // ok
    };
  }
}

abstract class AbsClass {
  abstract m(): typeof arguments;
}
declare const ac: AbsClass;
const acRes: IArguments = ac.m(); // ok
ac.m().forEach(() => {}); // error: prop-missing
