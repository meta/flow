/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow
 */

declare class FA<T> { m<U extends T>(u: U): U }

declare const fx: FA<string>['m'];
const fy: FA<number>['m'] = fx; // ERROR
