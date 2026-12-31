---
title: Flowlint Comments
slug: /linting/flowlint-comments
description: "Control lint rule severity within a file using flowlint, flowlint-line, and flowlint-next-line comments."
---

You can use `flowlint` comments to specify more granular lint settings within a file.
These comments come in three forms:
* [flowlint](#toc-flowlint)
* [flowlint-line](#toc-flowlint-line)
* [flowlint-next-line](#toc-flowlint-next-line)

In all forms, whitespace and asterisks between words are ignored, allowing for flexible formatting.

### flowlint {#toc-flowlint}
The basic `flowlint` comment takes a comma-delimited list of `rule:severity` pairs and
applies those settings for the rest of the source file until overridden. This has
three primary purposes: applying settings over a block, applying settings over a file,
and applying settings over part of a line.

**Settings over a block of code:**
Use a pair of `flowlint` comments to turn a rule off temporarily and then restore it. For example, the two calls between these comments are exempt from `unused-promise`:

```js flow-check
// flowlint unused-promise:error
declare function logEvent(): Promise<void>;

// flowlint unused-promise:off
logEvent(); // OK
logEvent(); // OK
// flowlint unused-promise:error
logEvent(); // ERROR: the rule applies again
```

**Settings over a file:**
A `flowlint` comment at the top of a file sets the severity for the whole file unless another comment overrides it:

```js flow-check
// flowlint sketchy-null:error
function enabled(flag: ?boolean): boolean {
  if (flag) return true; // ERROR: false and null both skip this branch
  return false;
}
```

**Settings over part of a line:**
A `flowlint` setting takes effect at the comment itself. Here the first check is exempt but the second one isn't:

```js flow-check
// flowlint sketchy-null-bool:error
function both(a: ?boolean, b: ?boolean) {
  if (/* flowlint sketchy-null-bool:off */ a /* flowlint sketchy-null-bool:error */ && b) {} // ERROR: b
}
```

### flowlint-line {#toc-flowlint-line}
A `flowlint-line` comment changes the severity only on the line containing the comment:

```js flow-check
// flowlint sketchy-null-bool:error
function check(a: ?boolean, b: ?boolean) {
  if (a) {} // flowlint-line sketchy-null-bool:off
  if (b) {} // ERROR
}
```

### flowlint-next-line {#toc-flowlint-next-line}
`flowlint-next-line` changes the severity only on the line immediately after the comment:

```js flow-check
// flowlint sketchy-null-bool:error
function check(a: ?boolean, b: ?boolean, c: ?boolean) {
  if (a) {} // ERROR
  // flowlint-next-line sketchy-null-bool:off
  if (b) {} // OK
  if (c) {} // ERROR
}
```

## See Also {#toc-see-also}

- [Lint Rule Reference](./rule-reference.md) — all available lint rules and their descriptions
- [`.flowconfig [lints]`](../config/lints.md) — configuring lint severities project-wide
