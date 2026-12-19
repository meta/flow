// A general `symbol` computed key in an object literal creates a `symbol`
// index signature (`{[symbol]: T}`), matching `string` and `number` computed
// keys and TypeScript (GH #3258).

const x = {[Symbol.for('foo')]: 42};
x[Symbol.for('foo')] as number; // OK
x[Symbol.for('foo')] as string; // ERROR: number ~> string
x[Symbol.for('bar')] = 43; // OK
x[Symbol.for('bar')] = 'bad'; // ERROR: string ~> number
x['foo']; // ERROR: prop-missing
x.foo; // ERROR: prop-missing

declare const s: symbol;
const xVar = {[s]: true};
xVar as {[key: symbol]: boolean}; // OK
xVar as {}; // ERROR: indexed vs exact
xVar as {...}; // OK

// Multiple `symbol` computed keys share the indexer.
const xMulti = {[Symbol.for('a')]: 1, [Symbol.for('b')]: 2};
xMulti as {[key: symbol]: number}; // OK
const xMultiBad = {[Symbol.for('a')]: 1, [Symbol.for('b')]: 'bad'}; // ERROR: string ~> number

// Contextual hints flow into computed values.
const h1: {[key: symbol]: (a: number) => number} = {
  [Symbol.for('foo')]: a => a + 1,
};
const h2: {[key: symbol]: 1 | 2} = {
  [Symbol.for('a')]: 1,
  [Symbol.for('b')]: 2,
};
const h3: {[key: symbol]: 1 | 2} = {
  [Symbol.for('a')]: 1,
  [Symbol.for('b')]: 3, // ERROR: 3 ~> 1 | 2
};

// String-named properties do not overlap with a `symbol` computed key.
const withNamed = {a: 'hi', [Symbol.for('foo')]: 42};
withNamed.a as string; // OK
withNamed[Symbol.for('foo')] as number; // OK
withNamed as {a: string, [key: symbol]: number}; // OK

// A `symbol` computed key after a `unique symbol` property may overwrite it,
// whereas a `unique symbol` property after a `symbol` computed key overrides
// that specific key.
const u = Symbol('u');
const u2 = Symbol('u2');
const uniqueBeforeGeneral = {[u]: 'hi', [Symbol.for('foo')]: 42}; // ERROR: potential overwrite
const generalBeforeUnique = {[Symbol.for('foo')]: 42, [u]: 'hi'}; // OK
generalBeforeUnique[u] as string; // OK
generalBeforeUnique[u2] as number; // OK
generalBeforeUnique[s] as number; // OK

// A union of unique symbols after a `symbol` indexer unions with the indexer.
declare const u12: typeof u | typeof u2;
const afterSymDict = {[s]: 42, [u12]: 'hi'};
afterSymDict[u] as number | string | void; // OK
afterSymDict[u] as string | void; // ERROR: number ~> string | void

// Computed method with a `symbol` key.
const withMethod = {
  [Symbol.for('fn')](n: number): string {
    return String(n);
  },
};
withMethod[Symbol.for('fn')](1) as string; // OK
withMethod[Symbol.for('fn')]('bad'); // ERROR: string ~> number

// Destructuring and object rest.
const {[Symbol.for('foo')]: destructured} = {[Symbol.for('foo')]: 42};
destructured as number; // OK
destructured as string; // ERROR: number ~> string

const {a, ...rest} = withNamed;
a as string; // OK
rest[Symbol.for('foo')] as number; // OK
rest.a; // ERROR: prop-missing

// Spreads with `symbol` computed keys.
const baseExact = {a: 'hi'};
const sp1 = {...baseExact, [Symbol.for('foo')]: 42};
sp1 as {a: string, [key: symbol]: number}; // OK

const sp2 = {[Symbol.for('foo')]: 42, ...baseExact};
sp2 as {a: string, [key: symbol]: number}; // OK

const sp3 = {...x, [Symbol.for('bar')]: 99};
sp3[s] as number; // OK

const sp4 = {...x, [Symbol.for('bar')]: 'bad'}; // ERROR: string ~> number

// Generic and opaque keys bounded by `symbol`.
function genKey<K extends symbol>(k: K): {[key: K]: number} {
  const o = {[k]: 42};
  const kk: keyof typeof o = k; // OK: generic `K` is a key of `{[K]: number}`
  kk as symbol; // OK
  return o;
}

function genDisjointSymKeys<K1 extends symbol, K2 extends symbol>(
  k1: K1,
  k2: K2,
): {[key: symbol]: number} {
  return {[k1]: 1, [k2]: 2}; // OK: widens disjoint symbol-bounded keys to `symbol`
}

interface UniqueSymIface {
  [u]: number;
}
function genUniqueSymKey<K extends typeof u>(k: K): keyof UniqueSymIface {
  return k; // OK: generic bounded by unique symbol matches interface member
}

opaque type SymKey: symbol = symbol;
declare const sk: SymKey;
const opObj = {[sk]: 42};
opObj as {[key: SymKey]: number}; // OK

// Union keys involving `symbol`.
declare const strOrSym: string | symbol;
const uStrSym = {[strOrSym]: 42};
uStrSym['a'] as number; // OK
uStrSym[s] as number; // OK

declare const numOrSym: number | symbol;
const uNumSym = {[numOrSym]: 42};
uNumSym[0] as number; // OK
uNumSym[s] as number; // OK

declare const litOrSym: 'a' | symbol;
const uLitSym = {[litOrSym]: 42};
uLitSym['a'] as number; // OK
uLitSym[s] as number; // OK
uLitSym['b']; // ERROR: prop-missing

declare const maybeSym: ?symbol;
const badMaybeSym = {[maybeSym]: 42}; // ERROR: null or undefined only

declare const boolOrSym: boolean | symbol;
const badBoolSym = {[boolOrSym]: 42}; // ERROR: boolean only

// Writing a `symbol` computed property to an object without an index signature
// reports a missing index signature, matching `string` computed writes.
const emptyObj = {};
emptyObj[Symbol.for('foo')] = 42; // ERROR: prop-missing (missing index signature)

// Runtime enumeration, `keyof`, `Values`, `Object.freeze`, `Record`, and
// implicit instantiation.
Object.keys(x) as Array<empty>; // OK
(s in x) as boolean; // OK
type XKeys = keyof typeof x;
s as XKeys; // OK
'a' as XKeys; // ERROR: 'a' ~> symbol
type XValues = Values<typeof x>;
42 as XValues; // OK
'a' as XValues; // ERROR: 'a' ~> number

const frozen = Object.freeze({[Symbol.for('foo')]: 42});
frozen[s] as number; // OK
frozen[s] = 1; // ERROR: cannot-write

const recSym: Record<symbol, number> = {[Symbol.for('foo')]: 42}; // OK

declare function getKV<K, V>(o: {[key: K]: V}): [K, V];
const kv = getKV({[Symbol.for('foo')]: 42});
kv as [symbol, number]; // OK
kv as [string, number]; // ERROR: symbol ~> string
