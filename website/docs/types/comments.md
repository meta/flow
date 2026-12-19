---
title: Comment Types
slug: /types/comments
description: "Legacy Flow comment syntax for writing Flow type annotations inside comments. Prefer JSDoc types (@check-jsdoc) for new plain JavaScript files."
---

:::warning
Prefer [JSDoc Types](./jsdoc.md) (`@check-jsdoc`) for new plain JavaScript files that run without a compilation step. Flow comment syntax (`/*: */`, `/*:: */`, `/*flow-include */`) is a legacy Flow-specific syntax that can conflict with JavaScript tooling and formatters such as [Prettier](../tools/prettier.md).
:::

Flow supports a comment-based syntax, which makes it possible to use Flow
without having to compile your files. All [Flow type annotations](./index.md) can be embedded inside comments.

```js flow-check
/*::
type MyAlias = {
  foo: number,
  bar: boolean,
  baz: string,
};
*/

function method(value /*: MyAlias */) /*: boolean */ {
  return value.bar;
}

method({foo: 1, bar: true, baz: ["oops"]}); // Error
```

These comments allow Flow to work in plain JavaScript files without any
additional work.

## Comment types syntax {#toc-comment-types-syntax}

There are two primary pieces of the syntax: type includes and type annotations.

### Type include comments {#toc-comment-type-include}

If you want to have Flow treat a comment as if it were normal syntax, you can
do so by adding a double colon `::` to the start of the comment:

```js flow-check
/*::
type MyAlias = {
  foo: number,
  bar: boolean,
  baz: string,
};
*/

class MyClass {
  /*:: prop: string; */
}
```

This includes the code into the syntax that Flow sees:

```js flow-check
type MyAlias = {
  foo: number,
  bar: boolean,
  baz: string,
};

class MyClass {
  prop: string;
}
```

But JavaScript ignores these comments, so your code is valid JavaScript syntax:

```js flow-check
class MyClass {

}
```

This syntax is also available in a `flow-include` form:

```js flow-check
/*flow-include
type MyAlias = {
  foo: number,
  bar: boolean,
  baz: string,
};
*/

class MyClass {
  /*flow-include prop: string; */
}
```

### Type annotation comments {#toc-comment-type-annotation}

Instead of typing out a full include every time, you can also use the type
annotation shorthand with a single colon `:` at the start of the comment.

```js flow-check
function method(param /*: string */) /*: number */ {
  return 1;
}
```

This would be the same as including a type annotation inside an include comment.

```js flow-check
function method(param /*:: : string */) /*:: : number */ {
  return 1;
}
```

> **Note:** If you want to use optional function parameters you'll need to use
> the include comment form.

---

> **Special thanks to**: [Jarno Rantanen](https://github.com/jareware) for
> building [flotate](https://github.com/jareware/flotate) and supporting us
> merging his syntax upstream into Flow.

## See Also {#toc-see-also}

- [`comment_syntax_support`](../config/options.md#toc-comment-syntax-support) — `.flowconfig` option to restrict or disable comment syntax parsing
- [JSDoc Types](./jsdoc.md) — recommended way to type-check plain JavaScript files without a compilation step
- [Type Annotations](./index.md) — the standard (non-comment) syntax for Flow type annotations
- [Type Aliases](./aliases.md) — defining named types (usable inside `/*:: */` comment blocks)
- [Functions](./functions.md) — function parameter and return type syntax (used with `/*: */` shorthand)
