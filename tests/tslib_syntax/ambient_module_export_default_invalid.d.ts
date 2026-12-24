/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare module 'export-default-method-body' {
  export default class {
    m(x: number) {} // ERROR
  }
}
declare module 'export-default-implementation' {
  function g() { // ERROR
    return 1;
  }
  export default g;
}
