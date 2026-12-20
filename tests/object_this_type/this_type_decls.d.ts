/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export type ObjectDescriptor<D, M> = {
  data?: D;
  methods?: M & ThisType<D & M>;
};
export declare function makeObject<D, M>(desc: ObjectDescriptor<D, M>): D & M;

export declare function withCustomThis(
  o: {x: number; m(): string} & ThisType<{custom: string}>,
): void;

export declare function withAnyThis(
  o: {x: number; m(): number} & ThisType<any>,
): void;

export declare function withVoidThis(
  o: {x: number; m(): void} & ThisType<void>,
): void;
