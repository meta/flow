// @flow
// @check-jsdoc

/**
 * @template T
 * @typedef {{value: T}} Box
 */
({value: 1}) as Box<number>; // OK
({value: 1}) as Box<string>; // ERROR

/**
 * @template {string} K - the key
 * @template [V=number]
 * @typedef {{key: K, value: V}} Entry
 */
({key: 'a', value: 1}) as Entry<'a'>; // OK
({key: 'a', value: 1}) as Entry<'a', string>; // ERROR
declare const badEntry: Entry<number>; // ERROR

// The constraint bounds the first parameter only.
/**
 * @template {string} A, B
 * @typedef {[A, B]} Pair
 */
['a', 1] as Pair<string, number>; // OK

// Each typedef takes the templates written before it.
/**
 * @template {number} N
 * @typedef {N} Num
 * @template S
 * @typedef {S} Same
 * @typedef {{value: U}} After
 * @template U
 */ // ERROR: U is not declared
1 as Num<1>; // OK
'' as Same<string>; // OK
declare const badNum: Num<string>; // ERROR

/**
 * @template out T
 * @typedef {{readonly value: T}} ReadBox
 */
declare const readNum: ReadBox<number>;
readNum as ReadBox<number | string>; // OK

/**
 * @template out T
 * @typedef {(value: T) => void} BadSink
 */ // ERROR: T is used in an input position

/**
 * @template [S='a]b'], [U]
 * @typedef {{s: S, u: U}} Bracketed
 */
({s: 'a]b', u: 1}) as Bracketed<'a]b', number>; // OK

/**
 * @template T,
 * @typedef {{value: T}} TrailingComma
 */
({value: 1}) as TrailingComma<number>; // OK

/**
 * @template out - a parameter named `out`
 * @typedef {{value: out}} NamedOut
 */
({value: 1}) as NamedOut<number>; // OK

/**
 * @template out in T
 * @typedef {{value: T}} BadModifiers
 */ // ERROR: T is not declared

// A tag inside the constraint of a template is part of the constraint.
/**
 * @template {`
 * @template U
 * `} T
 * @typedef {[T, U]} InConstraint
 */ // ERROR: U is not declared

export const value = 1;
