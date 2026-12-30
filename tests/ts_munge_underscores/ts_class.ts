/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export class TsBase {
  _prop: number = 1;
  _method(): string {
    return 'ok';
  }
  static _sprop: number = 2;
  static _smethod(): string {
    return 'ok';
  }
}

export class TsSub extends TsBase {
  test(): [number, string, number, string] {
    return [this._prop, this._method(), TsSub._sprop, TsSub._smethod()];
  }
}

export class TsBadSub extends TsBase {
  _prop: string = 'bad'; // error: override incompatible with TsBase._prop
}
