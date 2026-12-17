import type {
  Branded,
  CaptureByInfer,
  CaptureFn,
  CaptureMapped,
  ContraTuple,
  DoubleNarrow,
  ElemNarrow,
  InvariantNarrow,
  Nested,
  ParsedOptionKeys,
  TokenForOptions,
  TupleWrapped,
} from './indexed_access_narrowing_defs';

type MyCfg = {
  readonly options: {
    readonly foo: {readonly type: 'string'},
    readonly bar: {readonly type: 'boolean', readonly default: false},
  },
};

// Concrete instantiations drop the narrowing constraint rather than leaking `& OptionsConfig`.
declare const keys: ParsedOptionKeys<MyCfg>;
keys as 'foo' | 'bar'; // ok
keys as 'foo'; // error: 'bar' is also a key
'baz' as ParsedOptionKeys<MyCfg>; // error: 'baz' is not a key

declare const tupleKeys: TupleWrapped<MyCfg>;
tupleKeys as 'foo' | 'bar'; // ok
tupleKeys as 'foo'; // error: 'bar' is also a key
'baz' as TupleWrapped<MyCfg>; // error: 'baz' is not a key

declare const tok: TokenForOptions<MyCfg>;
tok.name as 'foo' | 'bar'; // ok
tok.name as 'foo'; // error: 'bar' is also a token name

declare const tokEmpty: TokenForOptions<{readonly options: void}>;
tokEmpty as empty; // ok

declare const elem: ElemNarrow<{a: 'hi', b: 1}, 'a'>;
elem as 'hi'; // ok
elem as 'bye'; // error

declare const nested: Nested<{readonly a: {readonly b: 'hello'}}>;
nested as 'hello'; // ok
nested as 'world'; // error

declare const dbl: DoubleNarrow<{readonly x: {readonly a: 'hi', readonly b: 42}}>;
dbl as ['hi', 42]; // ok
dbl as ['hi', 99]; // error

declare const inv: InvariantNarrow<{readonly k: 'hi'}>;
declare const box: {get(): 'hi', set(x: 'hi'): void};
inv(box) as {get(): 'hi', set(x: 'hi'): void}; // ok

declare const branded: Branded<{readonly k: string & {__brand: 'Id'}}>;
branded as string; // ok
branded as number; // error: branded primitive must not collapse to empty

// Cross-file capture avoidance under inner binders.
declare const captureFn: CaptureFn<{readonly k: 'hi'}, string>;
captureFn<number>() as 'hi'; // ok
captureFn<number>() as boolean; // error

declare const captureMapped: CaptureMapped<{readonly k: 'hi'}, string>;
captureMapped.x as 'hi'; // ok
captureMapped.x as boolean; // error

declare const captureInfer: CaptureByInfer<{readonly k: 'hi'}, string, 42>;
captureInfer[0] as 42; // ok
captureInfer[1] as 'hi'; // ok
captureInfer[1] as boolean; // error

// Contravariant tuple must not narrow.
declare const contra: ContraTuple<{readonly k: string | number}>;
contra as 'hello'; // error
const validContra: ContraTuple<{readonly k: string | number}> = 42; // ok
