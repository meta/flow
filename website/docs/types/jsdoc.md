---
title: JSDoc Types
slug: /types/jsdoc
description: "How to type-check plain JavaScript files using JSDoc @type, @typedef, and @template annotations with @check-jsdoc."
---

import {SinceVersion} from '../../components/VersionTags';

Flow can type-check JSDoc `@type`, `@typedef`, and `@template` annotations in plain JavaScript files that opt in with `@check-jsdoc`. Because JSDoc annotations are standard JavaScript comments, your code runs without a compilation step and stays compatible with formatters like [Prettier](../tools/prettier.md) and other JavaScript tooling.

When your project uses a build step to strip types, prefer standard [Flow type annotations](./index.md). When a file must remain plain JavaScript (such as a Node script or config file), prefer JSDoc types over Flow's legacy [comment syntax](./comments.md).

## Enabling JSDoc checking <SinceVersion version="0.349" /> {#toc-enabling}

Add `@check-jsdoc` to the file's docblock alongside `@flow`:

```js
// @flow
// @check-jsdoc
```

Block docblocks work as well:

```js
/**
 * @flow
 * @check-jsdoc
 */
```

Without `@check-jsdoc`, Flow ignores JSDoc type tags for type checking. `@check-jsdoc` applies to JavaScript files (such as `.js`, `.jsx`, `.mjs`, `.cjs`) and is ignored in TypeScript files and library definitions. No `.flowconfig` option is required.

## Basic Usage {#toc-basic-usage}

```js flow-check
// @check-jsdoc

/**
 * @typedef {{
 *   name: string,
 *   age: number,
 * }} User
 */

/** @type {(user: User) => string} */
function formatUser(user) {
  return `${user.name} (${user.age})`;
}

formatUser({name: 'Ada', age: 36}); // OK
formatUser({name: 'Ada', age: '36'}); // ERROR
```

## Annotating Values with `@type` {#toc-type-tag}

### Variables and destructuring {#toc-variables}

Place `/** @type {Type} */` immediately before a variable declaration, top-level destructuring pattern, or loop binding:

```js flow-check
// @check-jsdoc

/** @type {number | string} */
let id = 1;
id = 'abc'; // OK
id = true; // ERROR

/** @type {Array<number>} */
const scores = [];
scores.push(10); // OK
scores.push('bad'); // ERROR

/** @type {{x: number, y: string}} */
const {x, y} = {x: 1, y: 'hello'};
/** @type {number} */
const n = x; // OK
/** @type {number} */
const bad = y; // ERROR

// Multi-declarator statements annotate each binding inline
let /** @type {number} */ a = 1, /** @type {string} */ b = 'hi';
a = 'bad'; // ERROR
b = 2; // ERROR
```

### Functions and parameters {#toc-functions}

Annotate an entire function declaration with a function type (including generics, `this` parameters, and [type guards](./type-guards.md)), or annotate individual parameters and rest parameters inline:

```js flow-check
// @check-jsdoc

/** @type {(x: number, y?: string) => boolean} */
function check(x, y) {
  return x > 0 && y !== '';
}
check(1); // OK
check(1, 'ok'); // OK
check('bad'); // ERROR

/** @type {<T>(value: T) => T} */
function identity(value) {
  return value;
}
/** @type {number} */
const num = identity(42); // OK
/** @type {string} */
const badNum = identity(42); // ERROR

/** @type {(value: unknown) => value is string} */
function isString(x) {
  return typeof x === 'string'; // OK: `value` refers to the first parameter, `x`
}
/** @type {(v: unknown) => number} */
function measure(v) {
  return isString(v) ? v.length : 0; // OK: `v` is a string in the true branch
}

/** @type {(value: unknown) => value is string} */
function brokenIsString(x) {
  return true; // ERROR: this doesn't establish that x is a string
}

/** @type {(x: number) => string} */
const toLabel = x => String(x);
toLabel(1); // OK
toLabel('bad'); // ERROR

function join(/** @type {string} */ sep, /** @type {Array<string>} */ ...parts) {
  return parts.join(sep);
}
join(',', 'a', 'b'); // OK
join(',', 1); // ERROR
```

You can also annotate a function declaration with a named function type alias (`/** @type {MyCallback} */`).

### Classes, objects, and assignments {#toc-classes-and-objects}

`@type` works on class fields (public, static, `#private`, and uninitialized), class methods, getters, setters, object literal members, property assignments, and exports:

```js flow-check
// @check-jsdoc

class Counter {
  /** @type {number | string} */
  value = 0;

  /** @type {number} */
  #step = 1;

  /** @type {(delta: number) => number} */
  add(delta) {
    return delta + this.#step;
  }

  /** @type {string} */
  get label() {
    return String(this.value);
  }

  /** @type {number} */
  set step(next) {
    this.#step = next;
  }
}

const counter = new Counter();
counter.value = 'reset'; // OK
counter.value = false; // ERROR
counter.add('bad'); // ERROR
counter.step = 'bad'; // ERROR

const config = {
  /** @type {number | string} */
  port: 8080,
  /** @type {(host: string) => string} */
  formatUrl(host) {
    return `https://${host}`;
  },
};
config.port = '8080'; // OK
config.port = false; // ERROR
config.formatUrl(123); // ERROR

function handler() {}
/** @type {number | string} */
handler.tag = 1;
handler.tag = 'v2'; // OK
handler.tag = false; // ERROR
```

On classes, constructors ignore method-level `@type` (annotate constructor parameters inline instead), and class methods require a literal function type (`(x: number) => string`) rather than a named function type alias.

For CommonJS and ES modules, `@type` also applies to `exports.foo = ...`, `module.exports = ...`, `export const`, `export function`, and `export default`:

```js flow-check
// @check-jsdoc

/** @type {number | string} */
export const version = 1;

/** @type {{ok: boolean, code: number}} */
export default {ok: true, code: '200'}; // ERROR
```

## Type Aliases with `@typedef` and `@template` {#toc-typedef-and-template}

Use `@typedef {Type} Name` to declare a [type alias](./aliases.md), and `@template` directly above a `@typedef` in the same comment to declare generic type parameters:

```js flow-check
// @check-jsdoc

/**
 * @template {string} K
 * @template [V=number]
 * @typedef {{key: K, value: V}} Entry
 */

/** @type {Entry<'count'>} */
const okEntry = {key: 'count', value: 1}; // OK

/** @type {Entry<'count'>} */
const badEntry = {key: 'count', value: 'one'}; // ERROR

/** @type {Entry<number>} */ // ERROR: number does not satisfy string
const badKey = {key: 1, value: 1};

/**
 * @template out T
 * @typedef {{readonly value: T}} ReadBox
 */

/** @type {ReadBox<number>} */
const numBox = {value: 1};
/** @type {ReadBox<number | string>} */
const wideBox = numBox; // OK: T is covariant
```

Key `@typedef` and `@template` rules:

- **Scope and exports**: A top-level `@typedef` is automatically exported (`export type Name = Type`), so other modules can import it with `import type {Name} from './...'` or `import('./...').Name`. To keep a type file-local, use [`@flow-no-export`](#toc-flow-no-export). A `@typedef` inside a block (such as a function body) is local to that block.
- **Template parameters**: `@template` attaches only to the next `@typedef` in the same comment (for generic functions, write `<T>(...) => ...` inside `@type`). Multiple parameters can be comma-separated (`@template A, B`). A `{Constraint}` bounds the first parameter of that `@template` tag, `[T=Default]` sets a default type, and `in` / `out` variance modifiers are supported (put the modifier inside the brackets when combining with a default, e.g. `@template [out T=number]`).
- **Forward references**: Like `type` aliases, `@typedef` names can be referenced earlier in the same scope.

### Keeping a type local with `@flow-no-export` <SinceVersion version="0.354" /> {#toc-flow-no-export}

The Flow-specific `@flow-no-export` tag applies only to the **next** `@typedef` or `@opaque` in the **same comment**. An exported type can still use a private type:

**scores.js**
```js flow-check
// @check-jsdoc

/**
 * @flow-no-export
 * @typedef {number} Score
 * @typedef {Array<Score>} Scores
 */

/** @type {Scores} */
const results = [10, 20]; // OK
results.push('30'); // ERROR: expected a number
```

In another Flow file, you can import `Scores` but not `Score`:

```js
import type {Scores} from './scores'; // OK
import type {Score} from './scores'; // ERROR: Score isn't exported
```

## Opaque Types with `@opaque` {#toc-opaque}

Flow also supports a Flow-specific `@opaque` JSDoc tag to declare [opaque type aliases](./opaque-types.md) in `@check-jsdoc` files:

```
@opaque Name [super {Lower}] [extends {Upper}] [= {Impl}]
```

- With `= {Impl}`, `@opaque` declares an `opaque type` that is transparent inside the defining file and opaque outside.
- Without `= {Impl}`, `@opaque` declares an ambient `declare opaque type` that is opaque everywhere, including inside the defining file.
- Like `@typedef`, a top-level `@opaque` is automatically exported (unless preceded by `@flow-no-export` in the same comment), a block-scoped `@opaque` is local to that block, and `@template` tags directly above `@opaque` in the same comment declare its type parameters.

```js flow-check
// @check-jsdoc

/** @opaque UserID extends {string} = {string} */
/** @type {(s: string) => UserID} */
export function makeUserID(s) {
  return s; // OK: transparent inside defining file
}

/** @opaque Token extends {string} */
/** @type {(t: Token) => string} */
export function readToken(t) {
  return t; // OK: Token extends string
}
/** @type {Token} */
const badToken = 'raw'; // ERROR: ambient @opaque has no implementation type

/**
 * @template T
 * @opaque Box extends {ReadonlyArray<T>} = {Array<T>}
 */
/** @type {<T>(items: Array<T>) => Box<T>} */
export function makeBox(items) {
  return items; // OK
}
```

## Class Interfaces with `@implements` {#toc-implements}

Use `@implements {Interface}` (or `@implements Interface`) on a class declaration, `export default class`, `const C = class {}`, `module.exports = class {}`, or an object property holding a class expression to check that the class implements an interface (matching TypeScript's `@implements` tag):

```js flow-check
// @check-jsdoc

/** @typedef {interface {run(input: string): number}} Runnable */

/** @implements {Runnable} */
class GoodWorker {
  /** @type {(input: string) => number} */
  run(input) {
    return input.length;
  }
}

/** @implements {Runnable} */
class BadWorker {
  /** @type {(input: string) => string} */
  run(input) { // ERROR: string is incompatible with number
    return input;
  }
}
```

Multiple `@implements` tags may appear in the same JSDoc comment, and generic interfaces take type arguments (`@implements {Box<number>}`). Only the last JSDoc comment before the class attaches, and inline `import()` types are not supported directly inside `@implements` — bind an imported interface with `@typedef` first.

## Read-Only Properties with `@readonly` {#toc-readonly}

Use `@readonly` on class fields (public, static, computed, or `#private`) and object literal properties to mark them read-only (matching TypeScript's `@readonly` tag). Combine `@readonly` and `@type` in the same JSDoc comment when annotating a field's type:

```js flow-check
// @check-jsdoc

class Config {
  /** @readonly @type {number} */
  port = 8080;

  /** @readonly @type {string | null} */
  #secret = null;

  constructor(/** @type {string} */ secret) {
    this.#secret = secret; // OK in constructor
  }

  /** @type {() => void} */
  reset() {
    this.port = 0; // ERROR: cannot assign to readonly property
    this.#secret = null; // ERROR: cannot assign to readonly private field
  }
}

const flags = {
  /** @readonly */
  debug: false,
};
flags.debug = true; // ERROR: cannot assign to readonly property
```

## Importing Types in Plain JavaScript {#toc-importing-types}

Plain JavaScript files cannot contain `import type` statements, so use inline [`import()` types](./modules.md#toc-inline-import-types) and [`typeof import()`](./typeof.md#toc-imported-values) inside `@type` and `@typedef`:

```js
// @flow
// @check-jsdoc

/** @typedef {import('./types').User} User */

/** @type {User} */
const user = {name: 'Ada', age: 36};

/** @type {typeof import('./config').defaultPort} */
const port = 8080;
```

## Syntax Differences and Precedence {#toc-syntax-and-precedence}

Full Flow type syntax works inside `{...}`: exact objects (`{a: number}`), inexact objects (`{a: number, ...}`), unions, intersections, tuples, `keyof`, indexed access (`T[K]`), mapped types, conditional types, `unique symbol`, and multiline types with `*` margins and `//` comments.

### `?T` means `T | null` {#toc-nullable}

Inside JSDoc `{...}`, Flow follows JSDoc and TypeScript semantics where `?T` and `T?` mean **`T | null`**, not Flow's [maybe type](./maybe.md) (`T | null | undefined`). Write `T | null | undefined` explicitly when `undefined` is also allowed. Inside tuple types, use `[?T]` or `[T | null]` rather than postfix `[T?]`.

```js flow-check
// @check-jsdoc

/** @type {?number} */
let nullable = null;
nullable = 1; // OK
nullable = undefined; // ERROR: ?number in JSDoc is number | null

/** @type {number | null | undefined} */
let maybe = null;
maybe = undefined; // OK
```

### JSDoc and Closure shorthands {#toc-closure-shorthands}

Flow also accepts common JSDoc and Closure Compiler type forms inside `{...}`:

| JSDoc syntax | Flow equivalent |
|---|---|
| `?T`, `T?` | `T \| null` |
| `T=` (top-level or `function(...)` parameter) | `T \| undefined` |
| `*`, `?` (standalone) | `any` |
| `!T`, `T!` | `T` |
| `Array.<T>` | `Array<T>` |
| `String`, `Number`, `Boolean`, `Void`, `Undefined`, `Null` | `string`, `number`, `boolean`, `void`, `undefined`, `null` |
| `object` | `interface {}` (any non-primitive object) |
| `Object<V>`, `Object<K, V>` | `{[key: string]: V}`, `{[key: K]: V}` |
| `function(number, string=): boolean` | `(arg0: number, arg1?: string) => boolean` |
| `function(...number): number` | `(...arg0: Array<number>) => number` |
| `function(this: Ctx, number): void` | `(this: Ctx, arg0: number) => void` |
| `function(new: Cls, number)` | `new (arg0: number) => Cls` |

### Precedence {#toc-precedence}

- Explicit Flow syntax annotations always take precedence over JSDoc `@type`.
- When multiple comments precede a declaration, the last `@type` applies. A `@typedef` hides any `@type` written before it.
- Empty, malformed, or `@type {const}` tags are ignored as type annotations and prevent fallback to an earlier `@type` comment.

## Limitations {#toc-limitations}

- **Unsupported tags**: Only `@type`, `@typedef`, `@opaque`, `@flow-no-export`, `@template`, `@implements`, and `@readonly` are type-checked. Tags such as `@param`, `@returns`, `@property`/`@prop`, `@callback`, and `@import` are not checked. Use a function `@type` instead of `@param`/`@returns`, an inline object type in `@typedef` instead of `@property`, and inline `import('./mod').T` instead of `@import`.
- **No parenthesized casts**: `/** @type {T} */ (expr)` is not supported. Annotate a variable or property declaration instead.
- **No `@type {const}` assertions**: `@type {const}` does not narrow values like `as const`.
- **No dotted `@typedef` names**: Names such as `@typedef {number} NS.Member` are not declared.

## See Also {#toc-see-also}

- [Type Annotations](./index.md) — standard Flow type annotation syntax (recommended when using a build step)
- [Modules](./modules.md#toc-inline-import-types) — inline `import()` types for importing types without `import type` statements
- [Type Aliases](./aliases.md) — standard `type` alias declarations
- [Comment Types](./comments.md) — legacy Flow comment syntax (prefer JSDoc types for new code)
