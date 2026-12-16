type Map = Readonly<{[key: string]: string}>;

function Component<TMap extends Map>() {
  declare const map: TMap;

  function addToMap<TKey extends keyof TMap>(key: TKey, value: TMap[TKey]): TMap {
    return {
      ...map,
      [key]: value, // error: overwriting
    };
  }

  type KeysAlias<TMap extends Map> = keyof TMap;
  function addToMap2<TKey extends KeysAlias<TMap>>(
    key: TKey,
    value: TMap[TKey],
  ): TMap {
    return {
      ...map,
      [key]: value, // error: overwriting
    };
  }
}

import {TAB_KEYS} from './exported_keys';

type TabRecord = {
  trackTab: {a: number},
  effectTab: {b: string},
  aiPlaygroundTab: {c: boolean},
};

declare class RecordLike<T> {
  get<K extends keyof T>(key: K): T[K];
  set<K extends keyof T>(key: K, value: T[K]): this;
}

declare function readWithTwoKeys<K extends keyof TabRecord>(
  k1: K,
  k2: K,
): TabRecord[K];

function testImportedKeyWithAnyArg(
  state: RecordLike<TabRecord>,
  anyVal: any,
) {
  for (const key of TAB_KEYS) {
    const tabState = state.get(key); // error: prop-missing + invalid-computed-prop anchored on `key`
    state.set(key, tabState); // error: prop-missing + invalid-computed-prop anchored on `key`
    readWithTwoKeys(anyVal, key); // error: prop-missing + invalid-computed-prop anchored on `key`
  }
}
