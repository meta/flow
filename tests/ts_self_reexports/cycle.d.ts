/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// The recursive alias does not define the sibling function.
export {copy} from './cycle'; // ERROR
export function other(x: boolean): number;
