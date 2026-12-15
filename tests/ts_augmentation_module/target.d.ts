/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {Size} from './tdep';

export declare class Widget {
  name: string;
}

export interface Options {
  size: Size;
}

export declare function make(options: Options): Widget;
