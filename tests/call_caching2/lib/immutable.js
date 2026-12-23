// Copyright (c) Meta Platforms, Inc. and affiliates.

declare class MyIterable<S> { // $FlowFixMe[unsupported-syntax]
  static <V,Iter extends MyIterable<V>>(iter: Iter): Iter;
  static <T>(iter: Array<T>): MyIterable<T>;
  size: number;
}
