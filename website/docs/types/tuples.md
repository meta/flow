---
title: Tuples
slug: /types/tuples
description: "How to type tuples in Flow, including labeled elements, optional elements, typed rest elements, variance, and spread syntax."
---

A tuple describes an array by position. Each position can have a different type. By default the length is fixed:

```js flow-check
const pair: [string, number] = ["age", 42];
```

:::info TypeScript comparison
When you [spread a tuple with optional elements](../flow-vs-typescript.md#toc-tuple-spread-optional), later elements may shift positions. TypeScript can accept a fixed tuple annotation in this case, while Flow rejects it. For [tuple syntax](../flow-vs-typescript.md#toc-ts-only-syntax), use `[a: number, b?: string]` instead of `[number, string?]` and `Readonly<[T, S]>` instead of `readonly [T, S]`.
:::

## When to use this {#toc-when-to-use}

Use a tuple when the positions have specific meanings. A tuple can have [optional elements](#optional-tuple-elements) or a [typed rest element](#toc-tuple-rest). Use an [array](./arrays.md) for a variable-length list whose elements all share one type.

## Tuple Basics

JavaScript array literal values can be used to create both tuple and array types:

```js flow-check
const arr: Array<number> = [1, 2, 3]; // As an array type
const tup: [number, number, number] = [1, 2, 3]; // As a tuple type
```

In Flow you can create tuple types using the `[type1, type2, type3]` syntax:

```js flow-check
const tuple1: [number] = [1];
const tuple2: [number, boolean] = [1, true];
const tuple3: [number, boolean, string] = [1, true, "three"];
```

Starting in Flow 0.354, destructuring an array literal doesn't by itself make it a tuple. Without a [contextual type](../lang/annotation-requirement.md#toc-contextual-typing), Flow infers `Array<number | string>` for `[1, 'Ada']`. Add a tuple annotation to preserve each position's type, or use [`as const`](./const-expression.md) for a read-only tuple:

```js flow-check
const [id] = [1, 'Ada'];
id as number | string; // OK
id as number; // ERROR: the element could be a string

const [typedId]: [number, string] = [1, 'Ada'];
typedId as number; // OK

const pair = [1, 'Ada'] as const;
pair[0] as 1; // OK
pair[0] = 1; // ERROR: read-only
```

When you get a value from a tuple at a specific index, it will return the
type at that index:

```js flow-check
const tuple: [number, boolean, string] = [1, true, "three"];

const num: number = tuple[0]; // Works!
const bool: boolean = tuple[1]; // Works!
const str: string  = tuple[2]; // Works!
```

Trying to access an index that does not exist results in an index-out-of-bounds error:

```js flow-check
const tuple: [number, boolean, string] = [1, true, "three"];

const none = tuple[3]; // Error!
```

If Flow doesn't know which index you are trying to access it will return all
possible types:

```js flow-check
const tuple: [number, boolean, string] = [1, true, "three"];

function getItem(n: number) {
  const val: number | boolean | string = tuple[n];
  // ...
}
```

When setting a new value inside a tuple, the new value must match the type at
that index:

```js flow-check
const tuple: [number, boolean, string] = [1, true, "three"];

tuple[0] = 2;     // Works!
tuple[1] = false; // Works!
tuple[2] = "foo"; // Works!

tuple[0] = "bar"; // Error!
tuple[1] = 42;    // Error!
tuple[2] = false; // Error!
```

## Strictly enforced tuple length (arity) {#toc-strictly-enforced-tuple-length-arity}

The length of a tuple is its *arity*. For a tuple with only required elements, Flow enforces the exact length.

This means that a shorter tuple can't be used in place of a longer one:

```js flow-check
const tuple1: [number, boolean] = [1, true];

const tuple2: [number, boolean, undefined] = tuple1; // Error!
```

Also, a longer tuple can't be used in place of a shorter one:

```js flow-check
const tuple1: [number, boolean, undefined] = [1, true, undefined];

const tuple2: [number, boolean] = tuple1; // Error!
```

[Optional elements](#optional-tuple-elements) allow a range of lengths. A [typed rest element](#toc-tuple-rest) allows any number of additional elements of a particular type.

## Fixed-length tuples and arrays {#toc-tuples-don-t-match-array-types}

An `Array<T>` does not guarantee the length of a fixed tuple:

```js flow-check
const array: Array<number> = [1, 2];

const tuple: [number, number] = array; // Error!
```

You also can't pass a fixed-length tuple to a function expecting an `Array<T>`, since it
could mutate the tuple in an unsafe way (for example, `push`ing a third item onto it):

```js flow-check
const tuple: [number, number] = [1, 2];

const array: Array<number> = tuple; // Error!
```

However, you can pass it to a [`ReadonlyArray`](./arrays.md#toc-readonlyarray) type, since mutation is disallowed:

```js flow-check
const tuple: [number, number] = [1, 2];

const array: ReadonlyArray<number> = tuple; // Works!
```

## Cannot use mutating array methods on tuples {#toc-cannot-use-mutating-array-methods-on-tuples}

You cannot use `Array.prototype` methods that mutate the tuple, only ones that do not:

```js flow-check
const tuple: [number, number] = [1, 2];
tuple.join(', '); // Works!

tuple.push(3); // Error!
```

## Length refinement

You can refine a [union](./unions.md) of tuples by their length:

```js flow-check
type Union = [number, string] | [boolean];
function f(x: Union) {
  if (x.length === 2) {
    // `x` is `[number, string]`
    const n: number = x[0]; // OK
    const s: string = x[1]; // OK
  } else {
    // `x` is `[boolean]`
    const b: boolean = x[0];
  }
}
```

## Tuple element labels

> NOTE: This and the following sections require your tooling to be updated as described in the "Adoption" section at the end of this page.

You can add a label to tuple elements. This label does not affect the type of the tuple element,
but is useful in self-documenting the purpose of the tuple elements, especially when multiple elements have the same type.

```js flow-check
type Range = [x: number, y: number];
```

The label is also necessary to add a variance annotation or optionality modifier to an element (as without the label we would have parsing ambiguities).

## Variance annotations and read-only tuples

You can add [variance](../lang/variance.md)  annotations (to denote read-only/write-only) on labeled tuple elements, just like on object properties:

```js flow-check
type T = [readonly foo: number, writeonly bar: string];
```

This allows you to mark elements as read-only or write-only. For example:

```js flow-check
function f(readOnlyTuple: [readonly foo: number, readonly bar: string]) {
  const n: number = readOnlyTuple[0]; // OK to read
  readOnlyTuple[1] = 1; // ERROR! Cannot write
}
```

You can also use the [`Readonly`](./utilities.md#toc-readonly)  on tuple types as a shorthand for marking each property as read-only:

```js flow-check
type T = Readonly<[number, string]>; // Like marking each element readonly
```

## Optional tuple elements

You can mark tuple elements as optional with `?` after an element’s label. This allows you to omit the optional elements.
Optional elements must be at the end of the tuple type, after all required elements.

```js flow-check
type T = [foo: number, bar?: string];
[1, "s"] as T; // OK: has all elements
[1] as T; // OK: skipping optional element
```

You cannot write `undefined` to the optional element - add `| undefined` to the element type if you want to do so:

```js flow-check
type T = [foo?: number, bar?: number | undefined];
declare const x: T;
x[0] = undefined; // ERROR
[undefined] as T; // ERROR

x[1] = undefined; // OK: we've added `| undefined` to the element type
```

You can also use the [`Partial`](./utilities.md#toc-partial) and [`Required`](./utilities.md#toc-required) utility types to make all elements optional or required respectively:

```js flow-check
type AllRequired = [number, string];
[] as Partial<AllRequired>; // OK: like `[a?: number, b?: string]` now

type AllOptional = [a?: number, b?: string];
[] as Required<AllOptional>; // ERROR: like `[a: number, b: string]` now
```

Tuples with optional elements have an arity (length) that is a range rather than a single number. For example, `[number, b?: string]` has a length of 1-2.

## Tuple spread

You can spread a tuple type into another tuple type to make a longer tuple type:

```js flow-check
type A = [number, string];
type T = [...A, boolean]; // Same as `[number, string, boolean]`
[1, "s", true] as T; // OK
```

Tuple spreads preserve labels, variance, and optionality. You can also spread an array type at the end of a tuple to specify the type of the remaining elements.

At the value level, if you spread a tuple with optional elements into an array literal, then you cannot have anything after that spread and retain the tuple view of the array value.
That is because a tuple with optional elements has a length that's a range, so we don't know at what index any subsequent values would be at.
You can still type this value as the appropriate `Array<T>` type - only the tuple view of the value is affected.

```js flow-check
const a: [foo?: 1] = [];
[0, ...a, 2] as [0, 1 | undefined, 2]; // ERROR
[0, ...a, 2] as ReadonlyArray<number | undefined>; // OK

const c: [0, foo?: 1] = [0];
const d: [bar?: 2] = [2];
[...c, ...d] as [0, foo?: 1, bar?: 2]; // ERROR
[...c, ...d] as ReadonlyArray<number | undefined>; // OK
```

Flow reports this as `[invalid-tuple-arity]` ("array literal has an unknown number of elements"). The underlying reason is soundness: when the optional element is absent at runtime, the trailing positions shift left, so the static tuple shape no longer matches the runtime layout.

## Typed rest elements {#toc-tuple-rest}

Use a final `...Array<T>` for zero or more elements of type `T` after a known prefix. The tuple's `length` has type `number` rather than a fixed literal type:

```js flow-check
type Row = [string, ...Array<number>];
const labelOnly: Row = ['score']; // OK
const scores: Row = ['score', 1, 2]; // OK
const missing: Row = []; // ERROR: the first element is required
const wrong: Row = ['score', 'bad']; // ERROR: rest elements must be numbers

// A rest element must come last, even when inherited from a spread.
type Invalid = [...Array<number>, string]; // ERROR
type InvalidRow = [...Row, string]; // ERROR
```

Unlike a typed rest element, a bare trailing `...` doesn't constrain the types of the extra elements.

## Inexact tuples
Inexact tuple types work like [inexact objects](./objects.md#exact-and-inexact-object-types): they allow for unknown members at the end of the tuple.

```js flow-check
[] as [...]; // OK
[1] as [...]; // OK
[1] as [number, ...]; // OK
```

All tuples are subtypes of the inexact empty tuple `[...]`.

If you spread an inexact tuple, the result is also inexact.
You cannot define elements after the spread of an inexact tuple, since we wouldn't know at what index they should be.

```js flow-check
declare const x: [number, ...];
[0, ...x] as [number, number]; // ERROR: it's inexact
[0, ...x] as [number, number, ...]; // OK

[...x, 2]; // ERROR: can't have element after inexact spread
```

Inexact tuples allow you to require that a generic is a tuple, e.g.

```js flow-check
function mapTupleArray<T extends [...], R>(
  tuples: Array<T>, // An array of tuples
  f: (...args: T) => R, // Function args match the tuple's types
): Array<R> {
  return tuples.map(args => f(...args));
}
mapTupleArray(
  [[1, 'hi'], [3, 'bye']],
  (x: number, y: string) => y.length === x,
); // OK

declare const arrays: Array<Array<number>>;
mapTupleArray(arrays, (x: number, y: number) => x + y); // ERROR: array is not a tuple
```

## Adoption

To use labeled tuple elements (including optional elements and variance annotations on elements) and tuple spread elements,
you need to upgrade your infrastructure so that it supports the syntax:

- `prettier`: 3
- `babel` with `flow-parser/babel-plugin`. See [our Babel guide](../tools/babel.md) for setup instructions.
- `eslint` with `flow-eslint`. See [our ESLint guide](../tools/eslint.md) for setup instructions.

To use inexact tuples, upgrade to:
- `prettier`: 3.3
- `babel` with `flow-parser/babel-plugin`. See [our Babel guide](../tools/babel.md) for setup instructions.
- `eslint` with `flow-eslint`. See [our ESLint guide](../tools/eslint.md) for setup instructions.

## See Also {#toc-see-also}

- [Arrays](./arrays.md) — variable-length collections where all elements share one type
- [Unions](./unions.md) — disjoint tuple unions for type-safe tagged patterns
- [Objects](./objects.md) — another core data structure type in Flow
