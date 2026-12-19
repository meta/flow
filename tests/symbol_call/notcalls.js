// The two callees are read from the shape of the call. A spelling one step away
// from either of them is not one of them, so the call below is left alone and
// returns what its callee says it returns.

// `new Symbol()` is a runtime error, and it is not the call that mints.
const constructed = new Symbol(); // ERROR: `SymbolConstructor` has no construct signature
const fromConstructed = {[constructed]: 1};

// An optional call is a different expression, and one that can return `void`.
const optional = Symbol?.();
const fromOptional = {[optional]: 1};
fromOptional[Symbol()] as number; // OK: indexed by `symbol`, not a single key
type BadOptional = {[optional]: number}; // ERROR: `symbol` does not name a single property

// The registry lookup is read as the property `for` written as a name, so the
// bracketed spelling is an ordinary element access, which returns a plain
// `symbol`.
const bracketed = Symbol['for']('a key');
const fromBracketed = {[bracketed]: 1};
fromBracketed[Symbol()] as number; // OK: indexed by `symbol`, not a single key
type BadBracketed = {[bracketed]: number}; // ERROR: `symbol` does not name a single property

// Another static of `Symbol` is not the registry lookup.
declare const someSymbol: symbol;
const keyOf = Symbol.keyFor(someSymbol);
const fromKeyFor = {[keyOf]: 1}; // ERROR: `string | void` is not a key

// `for` on something else is not the registry lookup either.
declare const registry: {for: (key: string) => symbol};
const elsewhere = registry.for('a key');
const fromElsewhere = {[elsewhere]: 1};
fromElsewhere[Symbol()] as number; // OK: indexed by `symbol`, not a single key
type BadElsewhere = {[elsewhere]: number}; // ERROR: `symbol` does not name a single property
