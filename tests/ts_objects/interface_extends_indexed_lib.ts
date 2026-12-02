/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// .ts library declaring an interface that extends an indexed mapped type.

type Base = {
  [key: `data-${string}`]: string | undefined;
  className?: string;
  style?: unknown;
};

type Select<T, K extends keyof T> = {[P in K]: T[P]};

export interface InputProps extends Select<Base, Exclude<keyof Base, "style">> {
  label: string;
}
