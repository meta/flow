type Params = Readonly<{
  'a': boolean,
  'b': boolean,
}>;

declare const params: Params;

const test1 = <T extends keyof typeof params>(
  key: T,
): Params => {
  return {...params, [key]: true}; // ok: key set is normalized to StrT. error: indexed incompatible with Params
};

const test2 = <T extends keyof Params>(
  key: T,
): Params => {
  return {...params, [key]: true}; // ok: key set is normalized to StrT. error: indexed incompatible with Params
};

const test3 = <T extends 'a' | 'b'>(
  key: T,
): Params => {
  return {...params, [key]: true}; // ok: key set is normalized to StrT. error: indexed incompatible with Params
};

const test4 = (
  key: 'a' | 'b',
): {[key: string]: boolean, ...} => {
  return {[key]: true}; // okay
}

// Direct union key spread onto exact object
{
  type O = {foo: string, bar: string};
  declare const key: 'foo' | 'bar';
  declare const obj: O;
  const obj2: O = {...obj, [key]: ''}; // ok
  const obj2_aliased = {...obj, [key]: ''};
  const obj3: O = obj2_aliased; // ok
  const bad_val: O = {...obj, [key]: 123}; // error: 123 ~> string
  declare const key_extra: 'foo' | 'bar' | 'baz';
  const bad_key: O = {...obj, [key_extra]: ''}; // error: extra prop baz
  const incomplete: O = {[key]: ''}; // error: undefined ~> string
  const partial: {foo?: string, bar?: string} = {[key]: ''}; // ok
}

// Heterogeneous property types
{
  type Het = {foo: string, bar: number};
  declare const key: 'foo' | 'bar';
  declare const het: Het;
  const bad: Het = {...het, [key]: ''}; // error: '' ~> number on bar
  const ok: {foo: string, bar: number | string} = {...het, [key]: ''}; // ok
}

// Spread over indexed and inexact objects
{
  declare const key: 'foo' | 'bar';
  declare const dict: {[key: string]: number};
  const d_ok: {[key: string]: number} = {...dict, [key]: 3}; // ok
  const d_bad: {[key: string]: number} = {...dict, [key]: 'bad'}; // error
  const d_mixed = {...dict, [key]: 'str'};
  d_mixed.foo as number | string | void; // ok
  d_mixed.foo as number; // error: string | undefined ~> number

  declare const numDict: {[key: number]: boolean};
  const nd = {...numDict, [key]: 'str'};
  nd.foo as string | void; // ok (disjoint indexer)

  declare const inexactAll: {foo: string, bar: string, ...};
  const ia: {foo: string, bar: string, ...} = {...inexactAll, [key]: ''}; // ok
  declare const inexactSome: {foo: string, ...};
  const is = {...inexactSome, [key]: ''}; // error: cannot-spread-inexact
}

// Ordering with named props, non-literal computed keys, and multiple spreads
{
  type Ord = {foo: string, bar: string};
  declare const obj: Ord;
  declare const key: 'foo' | 'bar';
  declare const s: string;

  const after_named = {...obj, foo: 1, [key]: ''};
  after_named.foo as number | string; // ok
  after_named.bar as string; // ok

  const before_named = {...obj, [key]: 1, foo: ''};
  before_named.foo as string; // ok
  before_named.bar as string | number; // ok

  const after_dict = {[s]: 'str', [key]: 3};
  after_dict.foo as string | number | void; // ok
  after_dict.foo as number | void; // error: string ~> number | void

  const before_dict = {[key]: 3, [s]: 'str'}; // error: potential overwrite

  declare const unionObj: {foo: string, bar: string} | {foo: number, bar: number};
  const over_union = {...unionObj, [key]: ''};
  over_union as
    | {foo: string, bar: string}
    | {foo: number | string, bar: number | string}; // ok

  const frozen_const = {...obj, [key]: 'a'} as const;
  frozen_const.foo = 'b'; // error: readonly

  const spread_then_overwrite = {...{}, a: 1, [key]: 2, [s]: 'oops'}; // error: potential overwrite
  const spread_key_then_overwrite = {...{}, [key]: 1, [s]: 'oops'}; // error: potential overwrite
}

// Multi-indexer spreads, accessors, and non-trivial preceding indexer overlap
{
  function multi_generic_overlap<K extends string, J extends string>(
    o: {[k: K]: number, [k: J]: boolean},
    key: 'a' | 'c',
  ): void {
    const x = {...o, [key]: 'str'};
    if (x.a !== undefined && typeof x.a !== 'string') {
      const b: boolean = x.a; // error: number | boolean ~> boolean
    }
  }

  function multi_generic_with_string<K extends string>(
    o: {[k: K]: number, [k: string]: string},
    key: 'a' | 'c',
  ): void {
    const x = {...o, [key]: true};
    const bad: string | boolean | void = x.a; // error: number ~> string | boolean | void
  }

  declare const k_ab: 'a' | 'b';
  let n_val: number = 0;
  const o_getset = {
    get a(): number { return n_val; },
    set a(x: number) { n_val = x; },
    [k_ab]: 'boom', // error: potential overwrite
  };

  const o_get = {
    get a(): number { return n_val; },
    [k_ab]: 'boom', // error: potential overwrite
  };

  const o_set = {
    set a(x: number) { n_val = x; },
    [k_ab]: 'boom', // error: potential overwrite
  };

  const o_method = {
    a(): number { return 1; },
    [k_ab]: 'x',
  };
  o_method.a as (() => number) | string; // ok
  o_method.a = 'y'; // error: cannot-write (remains a method)

  function generic_dict_overlap<K extends string>(d: K, k: 'a' | 'b'): void {
    const o = {[d]: 'from_d', [k]: 42};
    const bad_g: number | void = o.a; // error: string ~> number | void
  }

  declare const num_k: number;
  declare const nan_k: 'NaN' | 'Infinity';
  const o_nan = {[num_k]: 'from_num', [nan_k]: 42};
  const bad_nan: number | void = o_nan.NaN; // error: string ~> number | void

  // Numeric literal key followed by number computed key does not falsely error
  const num_lit_and_expr: {[ratio: number]: string, ...} = {
    [1]: 'a',
    [4 / 5]: 'b',
  }; // ok

  // Mixed non-literal dict + union computed key after spread
  {
    type O2 = {foo: string, bar: string};
    declare const o: O2;
    declare const s: string;
    declare const k: 'foo' | 'bar';
    const mixed = {...o, [s]: 1, [k]: ''}; // ok
    mixed.foo as string | number; // ok
  }

  // Generic K extends keyof T preserves generic identity for Pick<T, K>,
  // and still detects potential overwrite against explicit properties.
  {
    type Msg = {a: string, b: number, c: boolean};
    const pickField = <K extends keyof Msg>(msg: Msg, k: K): Pick<Msg, K> => ({
      [k]: msg[k],
    }); // ok
    const badOverwrite = <K extends 'a' | 'b'>(k: K): unknown => ({
      a: 'hello',
      [k]: 42, // error: potential overwrite
    });
  }

  // Spread + non-literal dict + union key / optional spread preserves inexactness check
  {
    declare const inexactObj: {a: number, ...};
    declare const n: number;
    declare const k: 'b' | 'c';
    declare const opt: {b?: string};
    declare const empty: {};
    const badInexact = {...inexactObj, [n]: 42, [k]: 'hi'}; // error: cannot-spread-inexact
    const badInexactOpt = {...inexactObj, [n]: 42, ...opt}; // error: cannot-spread-inexact
    const badInexactViaEmpty = {...inexactObj, [n]: 42, ...empty, [k]: 'hi'}; // error: cannot-spread-inexact
  }

  // Spread over indexed object + inline dict + union key
  {
    declare const dict: {[key: string]: number};
    declare const s: string;
    declare const k: 'foo' | 'bar';
    const x: {[key: string]: number} = {...dict, [s]: 1, [k]: 2}; // ok
  }

  // Non-literal dict + union key around spreads (no phantom trailing indexer / no leak)
  {
    declare const s: string;
    declare const k: 'a' | 'b';
    declare const emptyObj: {};
    const beforeSpread = {[s]: 1, [k]: 'hi', ...emptyObj}; // ok
    declare const boolObj: {a: boolean};
    const acrossSpread = {[s]: 1, ...boolObj, [k]: 'hi'}; // ok
    acrossSpread.a as boolean | string; // ok (pre-spread `1` does not leak past `boolObj`)
  }

  // Computed props carried across spread keep earlier value type
  {
    declare const k1: string;
    declare const k2: string;
    declare const k3: string;
    declare const maybeStr: ?string;
    declare const cond: boolean;
    const obj = {
      [k1]: maybeStr,
      ...(cond && {[k2]: 'x'}),
      [k2]: 'y',
      [k3]: maybeStr,
    }; // ok
  }

  // Large heterogeneous computed-key objects emit a single grouped error instead of O(N^2)
  {
    type Big = {
      p01: 'v01', p02: 'v02', p03: 'v03', p04: 'v04',
      p05: 'v05', p06: 'v06', p07: 'v07', p08: 'v08',
      p09: 'v09', p10: 'v10', p11: 'v11', p12: 'v12',
    };
    declare const big: Big;
    declare const bk: keyof Big;
    const badBig: Big = {...big, [bk]: big[bk]}; // single grouped error
    const badBigNoSpread: Big = {[bk]: 'x'}; // single grouped error (shared key_loc)

    type BigHet = {
      p01: boolean, p02: boolean, p03: number, p04: number,
      p05: string, p06: string, p07: Array<string>, p08: Array<number>,
      p09: ?string, p10: ?number, p11: () => void, p12: {x: number},
    };
    declare const bigHet: BigHet;
    declare const hk: keyof BigHet;
    const badBigHet: BigHet = {...bigHet, [hk]: bigHet[hk]}; // single grouped error

    type AlmostBig = {
      p01: 'v01', p02: 'v01', p03: 'v01', p04: 'v01',
      p05: 'v01', p06: 'v01', p07: 'v01', p08: 'v01',
      p09: 'v01', p10: 'v01', p11: 'v01', p12: 'v12',
    };
    declare const almostBig: AlmostBig;
    const oneBadBig: AlmostBig = {...almostBig, [bk]: 'v01'}; // single detailed error on p12

    // Inline property keeps its own error alongside a grouped computed key
    declare const k1: 'a' | 'b';
    const mixedInlineAndComputed: {x: number, a?: number, b?: number} = {
      x: 'bad',
      [k1]: 'bad1',
    };
  }
}
