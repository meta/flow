---
title: Declaration Files
slug: /declarations
description: "A declaration file is a .flow file that declares the types of a module separately from its implementation. Use one to add types to a module you cannot or do not want to annotate directly."
---

A **declaration file** describes a module's exports separately from its implementation. For example, when you import `./Misc`, Flow can use `Misc.js.flow` to type the import instead of inferring the exports from `Misc.js`. Use this for generated code, JavaScript that must run without a build step, or a module whose public types you want to override.

## What's a Declaration File? {#toc-what-s-a-declaration-file}

When `Misc.js.flow` sits next to `Misc.js`, the declaration supplies the types that importers see. Flow can still report errors **inside** `Misc.js` if it's a checked file, but it doesn't check that the implementation matches the declaration.

If `Misc.js` is missing, Flow still resolves imports of `./Misc` using `Misc.js.flow`. The declaration supplies types, not a runtime implementation.

Declaration files can shadow both `.js` and `.json` files. Use `.js.flow` and `.json.flow`, respectively.

[Multi-platform projects](../react/multiplatform.md#toc-common-interface-file-in-js-flow) have a separate rule: Flow checks platform-specific implementations such as `Image.ios.js` against their common interface `Image.js.flow`.

### Which signature does an importer see? {#toc-imported-signature}

Suppose `isLeapYear` takes a number:

**src/Misc.js**
```js flow-check
export function isLeapYear(year: number): boolean {
  return year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
}
```

Now add a declaration file next to it that says the parameter is a string.
Declaration files use the same [declaration syntax](../libdefs/creation.md) as library definitions:

**src/Misc.js.flow**
```js flow-check
declare export function isLeapYear(year: string): boolean;
```

Flow checks both calls below against `Misc.js.flow`, even though `Misc.js` has a different signature:

```js title=src/LookBeforeYouLeap.js
import {isLeapYear} from './Misc';

isLeapYear('2020'); // OK: the declaration expects a string
isLeapYear(2020); // ERROR: number is incompatible with string
```

Remove `Misc.js.flow` and the results reverse: Flow accepts the number and rejects the string. Keep the declaration in sync with the implementation, or it can hide mistakes in callers.

## Inlining declarations in regular code {#toc-inlining-declarations-in-regular-code}

Sometimes it is useful to make declarations inline, as part of the source of
an implementation file.

In the following example, say you want to finish writing
the function `fooList` without bothering to mock up its dependencies first: a
function `foo` that takes a `number` and returns a `string`, and a class
`List` that has a `map` method. You can do this by including declarations for
`List` and `foo`:

```js flow-check
declare class List<T> {
  map<U>(f: (x: T) => U): List<U>;
}
declare function foo(n: number): string;

function fooList(ns: List<number>): List<string> {
  return ns.map(foo);
}
```

Just don't forget to replace the declarations with proper implementations.

## Generating declaration files {#toc-generating-declaration-files}

The `flow` binary itself does not emit declaration files. The separate [`flow-api-translator`](https://www.npmjs.com/package/flow-api-translator) npm package fills this gap: given a Flow source file, it produces a `.js.flow` declaration file or a TypeScript `.d.ts` file. This is the closest equivalent to TypeScript's `tsc --declaration` and `--emitDeclarationOnly` modes.

## See Also {#toc-see-also}

- [Library Definitions](../libdefs/index.md) — declaring types for third-party npm packages
- [Module Types](../types/modules.md) — importing and exporting types between modules
- [`.flowconfig [declarations]`](../config/declarations.md) — configuring declaration mode for third-party code
