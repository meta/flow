---
title: Creating Library Definitions
slug: /libdefs/creation
description: "How to create your own library definitions for third-party code, including declare syntax for modules, classes, and functions."
---

import {SinceVersion} from '../../components/VersionTags';

Before spending the time to write your own libdef, we recommend that you look to
see if there is already a libdef for the third-party code that you're addressing.
`flow-typed` is a [tool and repository](https://github.com/flow-typed/flow-typed/)
for sharing common libdefs within the Flow community -- so it's a good way to
knock out a good chunk of any public libdefs you might need for your project.

However sometimes there isn't a pre-existing libdef or you have third-party
code that isn't public and/or you really just need to write a libdef yourself.
To do this you'll start by creating a `.js` file for each libdef you're going to
write and put them in the `/flow-typed` directory at the root of your project.
In these libdef file(s) you'll use a special set of Flow syntax (explained
below) to describe the interfaces of the relevant third-party code.

## Declaring A Global Function {#toc-declaring-a-global-function}

To declare a global function that should be accessible throughout your project,
use the `declare function` syntax in a libdef file:

**flow-typed/myLibDef.js**
```js flow-check
declare function foo(a: number): string;
```

This tells Flow that any code within the project can reference the
`foo` global function, and that the function takes one argument (a `number`) and
it returns a `string`.

## Declaring A Global Class {#toc-declaring-a-global-class}

To declare a global class that should be accessible throughout your project,
use the `declare class` syntax in a libdef file:

**flow-typed/myLibDef.js**
```js flow-check
declare class URL {
  constructor(urlStr: string): void;
  toString(): string;

  static compare(url1: URL, url2: URL): boolean;
}
```

This tells Flow that any code within the project can reference the `URL` global
class. Note that this class definition does not have any implementation details
-- it exclusively defines the interface of the class.

## Declaring A Global Variable {#toc-declaring-a-global-variable}

To declare a global variable that should be accessible throughout your project,
use the `declare var`, `declare let`, or `declare const` syntax in a libdef file:

**flow-typed/myLibDef.js**
```js flow-check
declare const PI: number;
```

This tells Flow that any code within the project can reference the `PI` global
variable -- which, in this case, is a `number`.

## Declaring A Global Type {#toc-declaring-a-global-type}

To declare a global type that should be accessible throughout your project,
use the `declare type` syntax in a libdef file:

**flow-typed/myLibDef.js**
```js flow-check
declare type UserID = number;
```

This tells Flow that any code within the project can reference the `UserID`
global type -- which, in this case, is just an alias for `number`.

## Declaring A Global Namespace {#toc-declaring-a-global-namespace}

A namespace defines a collection of values and types:

```js flow-check
declare namespace Foo {
  declare const bar: string;
  type Baz = number;
}

Foo.bar as Foo.Baz; // error
```

To declare a global namespace that should be accessible throughout your project,
use the `declare namespace` syntax in a libdef file:

**flow-typed/myLibDef.js**
```js flow-check
declare namespace Foo {
  declare const bar: string;
  type Baz = number;
}
```

This tells Flow that any code within the project can reference the `Foo` global
namespace.

If a declared namespace only contains type declarations, then the namespace itself
can only be used in a type context.

**flow-typed/myTypeOnlyNamespace.js**
```js flow-check
declare namespace TypeOnlyFoo {
  type Baz = number;
}

TypeOnlyFoo; // error
type T = TypeOnlyFoo.Baz; // ok
```

## Declaring A Module {#toc-declaring-a-module}

Often, third-party code is organized in terms of modules rather than globals.
Flow offers two different ways to declare a module.

### Declaring a module in the `@flowtyped` directory {#toc-declaring-a-module-in-at-flowtyped}

Flow supports easily declaring third-party modules in the
`@flowtyped` directory at the root of the project. Before looking into `node_modules` for
the module specifier `foo/bar/baz`, Flow will look into `@flowtyped/foo/bar/baz.js.flow` and
`@flowtyped/foo/bar/baz/index.js.flow`.

For example, suppose the package `text-tools` exports a `format` function that accepts a callback. Declare the function and its callback type in the same file:

**@flowtyped/text-tools.js.flow**
```js
// @flow
export type Formatter = (value: string) => string;
declare export function format(text: string, fn: Formatter): string;
```

Import the function and type from the package name:

**src/message.js**
```js
// @flow
import {format} from 'text-tools';
import type {Formatter} from 'text-tools';

const shout: Formatter = text => text.toUpperCase();
const message: string = format('hello', shout); // OK
format(42, shout); // ERROR: expected a string
```

If you want to declare the types for a scoped package like `@my-company/library-a`, you can do

**@flowtyped/@my-company/library-a.js.flow**
```js
declare export const foo: string;
declare export const bar: number;
```

If you want to declare the types for a deeply nested module in a package like
`react-native/internals/foo`, you can do:

**@flowtyped/react-native/internals/foo.js.flow**
```js
declare export const SECRET_INTERNALS_Foo: {...};
```

This approach is preferable to the approach described [below](#toc-declaring-a-module-globally),
because editing these files will not trigger a restart of Flow server.

### Declaring a module in the global namespace  {#toc-declaring-a-module-globally}

You can also declare modules using the `declare module` syntax:

```js
declare module "some-third-party-library" {
  // This is where we'll list the module's exported interface(s)
}
```

For a single module, use the name you'd pass to `require` or `import`. To describe
an individual file imported by a relative path, use a [declaration file](../declarations/index.md).

#### Wildcard module names <SinceVersion version="0.347" /> {#toc-wildcard-module-names}

Use one `*` in a global library definition to describe a family of imports.
For example, suppose your bundler loads ordinary CSS as text and CSS modules
as maps of class names:

```js title=flow-typed/styles.js
declare module '*.css' {
  declare export default string;
}

declare module '*.module.css' {
  declare export default {readonly [name: string]: string};
}
```

```js title=src/Button.js
import css from './reset.css';
import styles from './Button.module.css';

css as string; // OK
styles.button as string; // OK
styles as string; // ERROR: the more specific pattern gives a map
```

An exact declaration wins over a wildcard. Among wildcard patterns, Flow prefers
the longest prefix before `*`, then the longest suffix. Here both prefixes are
empty, so `.module.css` wins over `.css`. A pattern with more than one `*`, such
as `themes/*/*.css`, is invalid.

#### Declaring An ES Module {#toc-declaring-an-es-module}

[ES modules](https://developer.mozilla.org/en-US/docs/web/javascript/reference/statements/export)
have two kinds of exports: A **named** export and a **default** export. Flow supports the ability
to declare either or both of these kinds of exports within a `declare module` body as follows:

###### Named Exports {#toc-named-exports}

**flow-typed/some-es-module.js**
```js
declare module "some-es-module" {
  // Declares a named "concatPath" export
  declare export function concatPath(dirA: string, dirB: string): string;
}
```

Note that you can also declare other things inside the body of the
`declare module`, and those things will be scoped to the body of the
`declare module` -- **but they will not be exported from the module**:

**flow-typed/some-es-module.js**
```js
declare module "some-es-module" {
  // Defines the type of a Path class within this `declare module` body, but
  // does not export it. It can only be referenced by other things inside the
  // body of this `declare module`
  declare class Path {
    toString(): string;
  }

  // Declares a named "concatPath" export which returns an instance of the
  // `Path` class (defined above)
  declare export function concatPath(dirA: string, dirB: string): Path;
}
```

###### Default Exports {#toc-default-exports}

**flow-typed/some-es-module.js**
```js
declare module "some-es-module" {
  declare class URL {
    constructor(urlStr: string): void;
    toString(): string;

    static compare(url1: URL, url2: URL): boolean;
  }

  // Declares a default export whose type is `typeof URL`
  declare export default typeof URL;
}
```

It is also possible to declare both **named** and **default** exports in the
same `declare module` body.

#### Declaring A CommonJS Module {#toc-declaring-a-commonjs-module}

CommonJS modules have a single value that is exported (the `module.exports`
value). To describe the type of this single value within a `declare module`
body, you'll use the `declare module.exports` syntax:

**flow-typed/some-commonjs-module.js**
```js
declare module "some-commonjs-module" {
  // The export of this module is an object with a "concatPath" method
  declare module.exports: {
    concatPath(dirA: string, dirB: string): string;
  };
}
```

Note that you can also declare other things inside the body of the
`declare module`, and those things will be scoped to the body of the
`declare module`, **but they will not be exported from the module**:

**flow-typed/some-commonjs-module.js**
```js
declare module "some-commonjs-module" {
  // Defines the type of a Path class within this `declare module` body, but
  // does not export it. It can only be referenced by other things inside the
  // body of this `declare module`
  declare class Path {
    toString(): string;
  }

  // The "concatPath" function now returns an instance of the `Path` class
  // (defined above).
  declare module.exports: {
    concatPath(dirA: string, dirB: string): Path
  };
}
```

NOTE: Because a given module cannot be both an ES module and a CommonJS module,
      it is an error to mix `declare export [...]` with
      `declare module.exports: ...` in the same `declare module` body.

## Declaration merging {#toc-declaration-merging}

Multiple `declare module 'name' { ... }` blocks in library definitions can describe the same module. Flow combines their exports, so one block can add a function overload or extend an interface declared in another. Names that a block doesn't export stay local to that block.

Not every declaration can merge. For example, two blocks that both export a `const` with the same name or both declare `module.exports` produce a `[libdef-override]` error. See [Declaration Merging](../lang/declaration-merging.md) for the supported combinations.

## See Also {#toc-see-also}

- [Declaration Files](../declarations/index.md) — an alternative approach using `.flow` files
- [Module Types](../types/modules.md) — how types are imported and exported between modules
