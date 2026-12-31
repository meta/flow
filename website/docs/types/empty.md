---
title: Empty
slug: /types/empty
description: "How the empty (bottom) type works in Flow, representing a type with no values that is a subtype of all other types."
---

The `empty` type has no values. It is the [subtype of all other types](../lang/type-hierarchy.md) (the [bottom type](https://en.wikipedia.org/wiki/Bottom_type)), the opposite of [`unknown`](./unknown.md).

```js flow-check
function throwIt(msg: string): empty {
  throw new Error(msg);
}
```

:::info TypeScript comparison
`empty` is Flow's bottom type — the same concept TypeScript spells `never`. See [Flow and TypeScript type spellings](../flow-vs-typescript.md#toc-type-spellings) for the full comparison.
:::

## When to use this {#toc-when-to-use}

Use `empty` as the return type of functions that never return (they always throw). You can also cast to `empty` to assert exhaustiveness — if you've refined away all members of a union, the remaining value should be `empty`:

```js flow-check
function f(x: 'a' | 'b'): number {
  switch (x) {
    case 'a':
      return 1;
    case 'b':
      return 2;
    default:
      return x as empty;
  }
}
```

If you add `'c'` to the union without handling it, the cast pinpoints the missing case. You can use this technique after a series of early returns too:

```js flow-check
function remaining(x: 'a' | 'b' | 'c'): number {
  if (x === 'a') return 1;
  if (x === 'b') return 2;
  return x as empty; // ERROR: x can still be 'c'
}
```

Flow also checks [enum switches](../enums/using-enums.md#toc-exhaustively-checking-enums-with-a-switch) and [`match`](../match/index.md#exhaustive-checking) for exhaustiveness without an explicit cast.

Since `empty` is the subtype of all types, all operations are permitted on something that has the `empty` type.
However since no values can be `empty`, this is "safe", unlike with [`any`](./any.md).

```js flow-check
const str = "hello";

if (typeof str === "string") {
  str as string; // Yes it's a string
} else {
  // Works! Since we will never enter this branch
  str as empty;
  const n: number = str + 1;
}
```

We put "safe" in quotes above, as due to type safety holes in your code or bugs within Flow itself,
it is possible to get values which are `empty` typed.

You can use the [coverage](../cli/coverage.md) command to identify code typed as `empty`.

## See Also {#toc-see-also}

- [Unknown](./unknown.md) — the supertype of all types (the opposite of `empty`)
- [Any](./any.md) — an unsafe escape hatch that is both the top and bottom type
- [Type Hierarchy](../lang/type-hierarchy.md) — how `empty`, `unknown`, and `any` relate in the full type hierarchy
- [Unions](./unions.md) — casting to `empty` in a `default` branch asserts exhaustiveness over union members
- [Match Expressions](../match/index.md) — pattern matching with built-in exhaustiveness checking
