---
title: "Modernizing Legacy Flow Syntax"
slug: /modernizing-legacy-syntax
description: "Migrate legacy Flow casts, bounds, variance, object and function types, and utility types to modern syntax. Distinguish parse errors, checker errors, and discouraged forms."
---

Use the modern spellings below when writing Flow. If older code fails to type-check, start with the diagnostic:

- [Parse errors](#toc-deprecated-syntax) — rewrite the syntax before Flow can check the file.
- [Checker errors](#toc-deprecated) — Flow recognizes the name or modifier but reports an error, not just a warning.
- [Removed features](#toc-removed) — replace the old feature or utility. Some replacements require more than a rename.
- [Discouraged forms](#toc-discouraged) — the checker still accepts these by default, but prefer the alternatives for new code.

## Syntax rejected by the parser {#toc-deprecated-syntax}

The `flow` binary reports `[ParseError]` for these forms. The standalone `flow-parser` package may still parse them for tools that migrate old code.

| Legacy Flow | Modern Flow | Version notes |
|---|---|---|
| `(x: T)` cast | [`x as T`](./types/casting.md) | `as` enabled by default since 0.229 |
| `<T: Bound>` | [`<T extends Bound>`](./types/generics.md#toc-adding-types-to-generics) | `extends` enabled by default since 0.302 |
| `{\| a: number \|}` exact | [`{a: number}`](./types/objects.md#exact-and-inexact-object-types) | Exact by default since 0.202 |
| `number => string` or `(number) => string` | Name the [function type parameter](./types/functions.md): `(value: number) => string` | Required since 0.341 |
| `{[string]: number}` | Label the [indexer key](./types/objects.md#toc-objects-as-maps): `{[key: string]: number}` | Required since 0.341 |

The removed [`%checks` predicate syntax](#toc-removed) also produces a parse error. Use a [type guard](./types/type-guards.md) instead.

## Removed {#toc-removed}

These forms are no longer supported. The version column refers to the removal of the old form.

| Legacy Flow | Modern rewrite | Removed in |
|---|---|---|
| `$Diff<A, B>` | Typically [`Omit<A, keyof B>`](./types/utilities.md#toc-omit) or restructuring. Not always semantically identical — handle case by case. | 0.268.0 |
| `$Rest<A, B>` | Same status as `$Diff`. Usually replaceable with [`Omit`](./types/utilities.md#toc-omit) + [spread](./types/objects.md#object-type-spread). | 0.267.0 |
| `$PropertyType<T, K>` | [`T[K]` (indexed access)](./types/indexed-access.md). | 0.266.0 |
| `$ElementType<T, K>` | [`T[K]` (indexed access)](./types/indexed-access.md). | 0.266.0 |
| `$TupleMap<T, F>` | [Mapped type](./types/mapped-types.md) with the body of `F` inlined — e.g. `$TupleMap<T, <V>(V) => Promise<V>>` becomes `{[K in keyof T]: Promise<T[K]>}`. | 0.248.0 |
| `$TupleMapi<T, F>` | [Mapped type](./types/mapped-types.md) with key access and `F` inlined — e.g. `{[K in keyof T]: [K, T[K]]}`. | 0.248.0 |
| `%checks` predicate functions | [Type guards](./types/type-guards.md) — e.g. `function isString(x: unknown): boolean %checks` becomes `function isString(x: unknown): x is string`. | 0.248.0 |
| `$Call<F, ...Args>` | [`ReturnType<F>`](./types/utilities.md#toc-return-type) plus [indexed access](./types/indexed-access.md), or a [conditional type](./types/conditional.md) with `infer`. | 0.247.0 |
| `$ObjMap<O, F>` | [Mapped type](./types/mapped-types.md) with `F` inlined — e.g. `$ObjMap<O, <V>(V) => Promise<V>>` becomes `{[K in keyof O]: Promise<O[K]>}`. | 0.246.0 |
| `$ObjMapi<O, F>` | [Mapped type](./types/mapped-types.md) with key access and `F` inlined — e.g. `{[K in keyof O]: [K, O[K]]}`. | 0.246.0 |
| `React.Element<typeof Foo>` | Prefer [render types](./react/render-types.md) when expressing composition constraints ("a `Menu` only renders `MenuItem`s") — that is what most uses of `React.Element<typeof Foo>` were really expressing. For generic "any element / any node" positions, use `React.MixedElement` / `React.Node`. Reach for `ExactReactElement_DEPRECATED<typeof Foo>` only as an escape hatch when exact element identity is genuinely required. | 0.245.0 |
| `$Shape<T>` | [`Partial<T>`](./types/utilities.md#toc-partial). **Not always semantically identical** — `$Shape` was permissive about depth in ways `Partial` is not, so migrate per call site rather than blindly renaming. | 0.206.0 |
| `$Partial<T>` | [`Partial<T>`](./types/utilities.md#toc-partial). | 0.203.0 |

## Deprecated forms that produce checker errors {#toc-deprecated}

Flow reports `[deprecated-utility]` for the old utility names and `[unsupported-syntax]` for legacy variance modifiers. The versions below refer to the modern spellings.

### Utility types {#toc-deprecated-utilities}

| Legacy Flow | Modern Flow | Replacement enabled by default since |
|---|---|---|
| `$Keys<T>` | [`keyof T`](./types/utilities.md#toc-keys) | 0.290 |
| `$ReadOnly<T>` | [`Readonly<T>`](./types/utilities.md#toc-readonly) | 0.290 |
| `$NonMaybeType<T>` | [`NonNullable<T>`](./types/utilities.md#toc-nonmaybe) | 0.290 |
| `$ReadOnlyArray<T>` | `ReadonlyArray<T>` | 0.290 |
| `$ReadOnlyMap<K, V>` / `$ReadOnlySet<T>` / `$ReadOnlyWeakMap<K, V>` / `$ReadOnlyWeakSet<T>` | `ReadonlyMap` / `ReadonlySet` / `ReadonlyWeakMap` / `ReadonlyWeakSet` | 0.290 |
| `$Values<T>` | [`Values<T>`](./types/utilities.md#toc-values) (renamed within Flow's own utilities) | 0.290 |
| `mixed` | [`unknown`](./types/unknown.md) | 0.290 |

### Variance modifiers {#toc-variance-modifiers}

Use property modifiers for fields and type parameter modifiers for generics. This does not affect `+readonly` or `-readonly` in [mapped types](./types/mapped-types.md#toc-signed-readonly).

| Legacy Flow | Modern Flow | Replacement enabled by default since |
|---|---|---|
| `+foo` / `-foo` property variance sigils | [`readonly foo`](./types/objects.md#read-only-object-properties) / `writeonly foo` keywords (`writeonly` is Flow-specific) | 0.315 |
| `+T` / `-T` type parameter variance sigils | [`out T` / `in T` keywords](./types/generics.md#toc-variance-sigils) | 0.315 |

## Discouraged {#toc-discouraged}

Flow accepts these forms by default, but prefer the alternatives in new code.

| Form | Recommended approach |
|---|---|
| `$Exact<T>` | Define the exact type first and derive inexact variants from it via [object type spread](./types/objects.md#object-type-spread) (`{...Exact, ...}`). See [`$Exact<T>` (Discouraged)](./types/utilities.md#toc-exact). |
| Flow comment syntax (`/*: T */`, `/*:: ... */`, `/*flow-include ... */`) | Use [JSDoc types (`@check-jsdoc`)](./types/jsdoc.md) for plain JavaScript files that run without a compilation step, or standard [Flow type annotations](./types/index.md) when a build step strips types. See [Comment Types](./types/comments.md). |

## `$`-prefixed utilities that are not deprecated {#toc-not-deprecated}

A few `$`-prefixed types remain first-class Flow utilities — the `$` is just part of the name, not a marker of being deprecated. They are esoteric and rarely encountered, but if you do hit one, keep using it. Examples include `$KeyMirror<O>` and `$Exports<...>`. See [Utility Types](./types/utilities.md) for the current list.

## See also {#toc-see-also}

- [Flow for TypeScript Users](./flow-vs-typescript.md) — broader comparison of Flow and TypeScript, including the TS-aligned subset of the renames covered here.
- [Utility Types](./types/utilities.md) — reference for Flow's current utility types.
- [Mapped Types](./types/mapped-types.md) — the modern replacement for `$ObjMap` / `$TupleMap` and friends.
- [Type Casting](./types/casting.md) — the `as` cast syntax that replaces `(x: T)`.
- [Indexed Access Types](./types/indexed-access.md) — the `T[K]` form that replaces `$PropertyType` / `$ElementType`.
- [Deprecated and removed `.flowconfig` options](./config/options.md#toc-deprecated-and-removed-options) — the `[options]` side of these migrations, including `casting_syntax` and `exact_by_default`, with the version each changed in.
