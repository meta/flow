---
title: Opaque Type Aliases
slug: /types/opaque-types
description: "How to use opaque type aliases in Flow to hide the underlying type representation outside of the defining module."
---

Opaque type aliases are type aliases that hide their underlying type outside of the file in which they are defined.

```js flow-check
opaque type ID = string;
```

:::info TypeScript comparison
Opaque types are Flow-only — TypeScript has no native equivalent. The common TS idiom is "branded types" (intersection with a private symbol-typed property), which is a userland pattern rather than a language feature. The boundary it enforces is weaker than Flow's file-scoped abstraction: TS brands are userland and forgeable with an `as` cast, and are structurally constructible when the brand key is exposed or string-keyed rather than a private `unique symbol`. See [Flow's opaque types](../flow-vs-typescript.md#toc-opaque-types) for the full comparison.
:::

## When to use this {#toc-when-to-use}

Use opaque types over regular [type aliases](./aliases.md) when you need to enforce abstraction boundaries across module boundaries — for example, preventing callers from treating an `ID` as a plain `string`. A regular `type ID = string` is transparent at every file boundary, so any consumer can treat an `ID` exactly like a `string`; `opaque type ID = string` keeps that transparency inside the defining file but seals the underlying type at the module boundary.

**`exports.js`**

```js flow-check
export type TransparentID = string;

export opaque type OpaqueID = string;
export function makeOpaqueID(s: string): OpaqueID { return s; }
```

**`imports.js`**

```js flow-check
// The importer's view: `TransparentID` is still `string`; `OpaqueID` is nominal.
declare type TransparentID = string;
declare opaque type OpaqueID;
declare function makeOpaqueID(s: string): OpaqueID;

const a: TransparentID = "abc"; // Works — transparent alias is interchangeable with string
const b: string = a; // Works — round-trips with no boundary

const oid: OpaqueID = makeOpaqueID("abc"); // Works — the only way to obtain an OpaqueID
const c: OpaqueID = "abc"; // Error — outside the defining file, string is not an OpaqueID
const d: string = oid; // Error — outside the defining file, OpaqueID is not a string
```

Use an opaque type without a lower bound when callers must obtain values through a function you control, as with IDs or sanitized strings. Add [bounds](#toc-subtyping-constraints) to let callers use an `ID` as a `string` or supply specific values directly. If you only want a descriptive name for a type, use a regular `type` alias.

## Opaque Type Alias Syntax {#toc-opaque-type-alias-syntax}

Opaque type aliases are created using the words `opaque type` followed by its
name, an equals sign `=`, and a type definition.

```js
opaque type Alias = Type;
```

You can add [bounds](#toc-subtyping-constraints) after the name. Use `super` for a lower bound, `extends` for an upper bound, or both in that order:

```js flow-check
opaque type Status super 'pending' | 'done' extends string = string;
```

You may also see `opaque type ID: string = string`. The colon specifies an upper bound, just like `opaque type ID extends string = string`.

The underlying type can itself be an opaque type:

```js flow-check
opaque type StringAlias = string;
opaque type ObjectAlias = {
  property: string,
  method(): number,
};
opaque type UnionAlias = 1 | 2 | 3;
opaque type AliasAlias extends ObjectAlias = ObjectAlias;
opaque type VeryOpaque extends AliasAlias = ObjectAlias;
```

## Opaque Type Alias Type Checking {#toc-opaque-type-alias-type-checking}

### Within the Defining File {#toc-within-the-defining-file}

When in the same file the alias is defined, opaque type aliases behave exactly
as regular [type aliases](./aliases.md) do.

```js flow-check
opaque type NumberAlias = number;

0 as NumberAlias;

function add(x: NumberAlias, y: NumberAlias): NumberAlias {
    return x + y;
}
function toNumberAlias(x: number): NumberAlias { return x; }
function toNumber(x: NumberAlias): number { return x; }
```

### Outside the Defining File {#toc-outside-the-defining-file}

When importing an opaque type alias, it behaves like a
[nominal type](../lang/nominal-structural.md#toc-nominal-typing), hiding its
underlying type.

**`exports.js`**

```js flow-check
export opaque type NumberAlias = number;
```

**`imports.js`**

```js flow-check
// In imports.js, NumberAlias is opaque — its underlying type (number) is hidden
declare opaque type NumberAlias;

0 as NumberAlias; // Error: 0 is not a NumberAlias!

function convert(x: NumberAlias): number {
  return x; // Error: x is not a number!
}
```

### Subtyping Constraints {#toc-subtyping-constraints}

An **upper bound** tells callers how they can use an opaque value. With `ID extends string`, callers can use an `ID` wherever a `string` is expected, but they can't turn an arbitrary string into an `ID`:

**`exports.js`**

```js flow-check
export opaque type ID extends string = string;
```

**`imports.js`**

```js flow-check
declare opaque type ID extends string;

function formatID(x: ID): string {
  return 'ID: ' + x; // OK
}

function toID(x: string): ID {
  return x; // ERROR: a string isn't necessarily an ID
}
```

A **lower bound** tells callers which values they can supply directly. For example, a library can accept two common status strings and still return other statuses. The caller can read any `Status` as a string, but only the two listed strings are guaranteed to be valid inputs:

```js flow-check
declare opaque type Status super 'pending' | 'done' extends string;
declare const status: Status;

'pending' as Status; // OK: part of the lower bound
status as string; // OK: the upper bound
'cancelled' as Status; // ERROR: not part of the lower bound
```

Flow checks that the lower bound is a subtype of the underlying type and that the underlying type is a subtype of the upper bound:

```js flow-check
opaque type Good extends {x: string, ...} = {x: string, y: number}; // OK
opaque type BadUpper extends string = number; // ERROR: number isn't a string
opaque type BadLower super string = 'done'; // ERROR: not every string is 'done'
```

### Generics {#toc-generics}

Opaque type aliases can also have their own [generics](./generics.md),
and they work exactly as generics do in regular [type aliases](./aliases.md#toc-type-alias-generics)

```js flow-check
opaque type MyObject<A, B, C> extends {foo: A, bar: B, ...} = {
  foo: A,
  bar: B,
  baz: C,
};

const val: MyObject<number, boolean, string> = {
  foo: 1,
  bar: true,
  baz: 'three',
};
```

### Library Definitions {#toc-library-definitions}

In [library definitions](../libdefs/index.md), use `declare opaque type` without an underlying type. You can still specify either or both bounds:

```js flow-check
declare opaque type Foo;
declare opaque type PositiveNumber extends number;
```

## See Also {#toc-see-also}

- [Type Aliases](./aliases.md) — regular (transparent) type aliases
- [Nominal & Structural Typing](../lang/nominal-structural.md) — opaque types are nominally typed, unlike regular type aliases
- [Generics](./generics.md) — opaque type aliases can be parameterized with generics
- [Library Definitions](../libdefs/index.md) — declaring opaque types in library definition files
