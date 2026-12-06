import type {
  AnyBoolGenericStr,
  ConcreteSharedDict,
  DupPair,
  SharedTvarDict,
  StrOrNumThenStr,
  StrThenStrOrNum,
  SymStrStrBool,
} from './unification_defs';

// Three-indexer unification with shared key/value types and swapped declaration order.
{
  declare const concrete: {v: ConcreteSharedDict};
  declare const generic: {v: SharedTvarDict<number, symbol>};
  declare function unifyTwo<X>(a: {v: X}, b: {v: X}): X;
  unifyTwo(generic, concrete); // OK
  unifyTwo(concrete, generic); // OK
}

// Flexible pairing (`any` and unresolved tvar keys) respects value compatibility
// instead of greedily pairing `[k: any]: boolean` with `[k: symbol]: string`.
{
  declare const a: {v: AnyBoolGenericStr<symbol>};
  declare const b: {v: SymStrStrBool};
  declare function unifyTwo<X>(x: {v: X}, y: {v: X}): X;
  unifyTwo(a, b); // OK
  unifyTwo(b, a); // OK
}

// Exact key matching does not conflate `string | number` with `string` via coercion.
{
  declare const arrA: Array<StrOrNumThenStr>;
  arrA as Array<StrThenStrOrNum>; // OK
}

// Duplicate identical-key indexers from generic instantiation unify with single indexer
// (both resolved and with unresolved key tvar).
{
  declare const dup: Array<DupPair<string>>;
  dup as Array<{[k: string]: number}>; // OK

  declare function unifyDup<K>(
    a: {v: DupPair<K>},
    b: {v: {[k: string]: number}},
  ): K;
  declare const singleNum: {v: {[k: string]: number}};
  unifyDup(singleNum, singleNum) as string; // OK: K binds to string
}
