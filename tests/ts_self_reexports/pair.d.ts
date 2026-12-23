/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// This alias has no concrete target on either side of the cycle.
export {hop as copy} from './bridgePair';
export function other(x: boolean): number;
