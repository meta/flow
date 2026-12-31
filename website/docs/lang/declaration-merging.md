---
title: Declaration Merging
slug: /lang/declaration-merging
description: "How Flow merges declarations of interfaces, classes, namespaces, and modules."
---

Flow lets several declarations of the same name combine into one. Two interfaces with the same name union their members; a `declare class` and an `interface` fold together; a function or class can carry static members declared in a sibling namespace. Merging primarily shows up in [library definitions](../libdefs/creation.md), though some forms also work in regular source files.

:::info TypeScript comparison
Like TypeScript, Flow can merge multiple declarations of a module in library definitions. This is different from [augmenting a module](../flow-vs-typescript.md#toc-module-augmentation) from a source file or adding properties at runtime.
:::

## The split-namespace model {#toc-split-namespace}

Each name independently inhabits a *value* namespace and a *type* namespace, so a single identifier can be both a value and a type without colliding. Value-side uses resolve through the value namespace; type-side uses resolve through the type namespace. Constructs usable in both namespaces (classes, enums) register once on the value side and the type side falls back to it.

```js flow-check
const A = 1;
interface A {} // OK — `A` lives in both namespaces independently

const x: number = A; // `A` resolves as a value (the const)
declare const y: A; // `A` resolves as a type (the interface)
```

## Supported merges {#toc-supported-merges}

- **`interface` + `interface`** — Flow combines declared and inherited members, including members from different `extends` clauses. Compatible duplicates are allowed; conflicting members are errors.
- **`declare class` + `interface`** — interface members fold into the class (either order).
- **`function` / `declare function` + `declare namespace`** — the namespace's type members fold into the function and are accessible as `fn.T` (either order).
- **`class` / `declare class` + `declare namespace`** — the namespace's type members fold into the class and are accessible as `Cls.T` (either order).
- **Multiple `declare module` blocks** — in [library definitions](../libdefs/creation.md#toc-declaration-merging), blocks for the same module combine compatible exports. Each block keeps its own local scope.

### Merging interfaces {#toc-merging-interfaces}

Both base interfaces contribute properties to `Entry`, even in an ordinary source file:

```js flow-check
interface Named { name: string; }
interface Dated { year: number; }
interface Entry extends Named {}
interface Entry extends Dated {}

declare const entry: Entry;
entry.name as string; // OK
entry.year as number; // OK
entry.year as string; // ERROR: year is a number
```

In source files, call signatures do not combine across declarations. Export the merged name once with `export type {Entry}` rather than putting `export` on both declarations.

In library definitions, call signatures form overloads. A declaration can omit trailing type parameters that have defaults, but not required parameters.

### Merging a declared class with an interface {#toc-declared-class-and-interface}

When a declared class and an interface both define the same method, their signatures form overloads. This works even in an ordinary source file:

```js flow-check
declare class Printer {
  print(value: number): void;
}
interface Printer {
  print(value: string): void;
}

declare const printer: Printer;
printer.print(42); // OK
printer.print('hello'); // OK
printer.print(true); // ERROR: neither overload accepts a boolean
```

### Merging a function with a namespace {#toc-function-and-namespace}

Use a `declare namespace` with the same name as a function to describe properties on the function and types associated with it:

```js flow-check
declare function label(text: string): string;
declare namespace label {
  declare const version: string;
  type Text = string;
}

const title: label.Text = label('Inbox'); // OK
label.version as string; // OK
label.version as number; // ERROR
```

The implementation must provide `label.version` at runtime. `label.Text` exists only as a type.

## Not supported {#toc-not-supported}

- **Runtime merging.** A `declare namespace` describes an API; it doesn't create properties at runtime. Flow has no [runtime `namespace` blocks](../flow-vs-typescript.md#toc-namespace-blocks).
- **Reopening a module from ordinary Flow source.** You cannot use `declare module 'name' { ... }` in a Flow `.js` file to augment a module. Put named module declarations in [library definitions](../libdefs/creation.md#toc-declaring-a-module-globally).

## See Also {#toc-see-also}

- [Library Definitions](../libdefs/creation.md) — where `declare class`, `declare namespace`, and module declarations are most often written
- [Declaration Files](../declarations/index.md) — `.flow` files that describe colocated source, another place ambient declarations appear
- [Interfaces](../types/interfaces.md) — interface members and `extends` mechanics
- [Flow for TypeScript Users — Declaration merging](../flow-vs-typescript.md#toc-declaration-merging) — per-case comparison with TypeScript
