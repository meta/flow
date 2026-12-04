/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import { Node, Sub, Box, Fn } from './declare_class_tparam_bound';

declare const node: Node;
declare const sub: Sub;
sub.config({ node: sub }); // OK
sub.config({ node: node }); // ERROR

// Like tsc, two instantiations of one declaration are compared without their bounds: `config` read
// off `Sub` has `this` = `Sub` in its bound, and `Node`'s has `this` = `Node`.
declare const subConfig: Sub['config'];
const nodeConfig: Node['config'] = subConfig; // OK
declare const omitted: Omit<Sub, 'sub'>;
const asNode: Node = omitted; // OK

// tsc accepts these too, although a caller of the upper bound may pick a `U` that the lower
// bound rejects.
declare const boxString: Box<string>['m'];
const boxNumber: Box<number>['m'] = boxString; // OK
declare const fnString: Fn<string>;
const fnNumber: Fn<number> = fnString; // OK

// A signature inside its own generic scope is not an instantiation, so its bounds are compared.
function rigid<V>(v: V): <T extends V>(x: T) => T {
  return rigid<number>(1); // ERROR
}

declare const written: <U extends string>(u: U) => U;
const writtenNumber: <U extends number>(u: U) => U = written; // ERROR
