---
title: FAQ
description: Have a question about using Flow? Check here first!
slug: /faq
---

## I checked that `foo.bar` is not `null`, but Flow still thinks it is. Why does this happen and how can I fix it?

Flow does not keep track of side effects, so any function call may potentially nullify your check.
This is called [refinement invalidation](./lang/refinements.md#toc-refinement-invalidations). Example:

```js flow-check
type Param = {
  bar: ?string,
}
function myFunc(foo: Param): string {
  if (foo.bar) {
    console.log("checked!");
    return foo.bar; // Error: if you remove the console.log, it works
  }

  return "default string";
}
```

You can get around this by storing your checked values in local variables:

```js flow-check
type Param = {
  bar: ?string,
}
function myFunc(foo: Param): string {
  if (foo.bar) {
    const bar = foo.bar;
    console.log("checked!");
    return bar; // Ok!
  }

  return "default string";
}
```

## I checked that my value is of type A, so why does Flow still believe it's A | B?

Refinement invalidation can also occur when variables are updated:

```js flow-check
type T = string | number;

let x: T = 'hi';

function f() {
  x = 1;
}

if (typeof x === 'string') {
  f();
  x as string; // Error
}
```

A work around would be to make the variable `const` and refactor your code to avoid the reassignment:

```js flow-check
type T = string | number;

const x: T = 'hi';

function f(x: T): number {
  return 1;
}

if (typeof x === 'string') {
  const xUpdated = f(x);
  xUpdated as number;
  x as string;
}
```

## I'm in a closure and Flow ignores the if check that asserts that `foo.bar` is defined. Why?

In the previous section we showed how refinements are lost after a function call. The exact same thing happens within closures, since
Flow does not track how your value might change before the closure is called:

```js flow-check
const people = [{age: 12}, {age: 18}, {age: 24}];
const oldPerson: {age: ?number} = {age: 70};
if (oldPerson.age) {
  people.forEach(person => {
    console.log(`The person is ${person.age} and the old one is ${oldPerson.age}`); // Error
  })
}
```

The solution here is to move the if check in the `forEach`, or to assign the `age` to an intermediate variable:

```js flow-check
const people = [{age: 12}, {age: 18}, {age: 24}];
const oldPerson: {age: ?number} = {age: 70};
if (oldPerson.age) {
  const age = oldPerson.age;
  people.forEach(person => {
    console.log(`The person is ${person.age} and the old one is ${age}`);
  })
}
```

## But Flow should understand that this function cannot invalidate this refinement, right?

Flow is not [complete](./lang/types-and-expressions.md#toc-soundness-and-completeness), so it cannot check all code perfectly. Instead,
Flow will make conservative assumptions to try to be sound.

## Why can't I use a function in my if-clause to check the type of a property?

A `boolean` return annotation tells Flow only what the function returns, not how the result [refines](./lang/refinements.md) its argument:

```js flow-check
const add = (first: number, second: number) => first + second;
const val: string | number = 1;
const isNumber = (x: unknown): boolean => typeof x === 'number';
if (isNumber(val)) {
  add(val, 2); // Error
}
```

For a simple arrow function like this one, Flow can [infer a type guard](./types/type-guards.md#refine-with-arrayfilter) if you omit `: boolean`. To make the narrowing explicit, use `x is number`. This also works for a function declaration, where leaving off the return annotation does not infer the guard:

```js flow-check
declare const val: string | number;

// The arrow's return type is inferred from its body.
const inferred = (x: unknown) => typeof x === 'number';
if (inferred(val)) {
  val as number; // OK
} else {
  val as string; // OK
}

// A type guard states the relationship explicitly.
function isNumber(x: unknown): x is number {
  return typeof x === 'number';
}
if (isNumber(val)) {
  val as number; // OK
}
```

## Why can't I pass an `Array<string>` to a function that takes an `Array<string | number>`

This happens because mutable arrays are *invariantly* typed — the element type must match exactly, not just be a subtype. See [Type Variance](./lang/variance.md) for a full explanation of invariance.

The function's argument allows `string` values in its array, but in this case Flow prevents the original array from receiving a `number`.
Inside the function, you would be able to push a `number` to the argument array, causing the type of the original array to no longer be accurate.

You can fix this error by changing the type of the argument to `ReadonlyArray<string | number>`, making it [covariant](./lang/variance.md#toc-covariance).
This prevents the function body from pushing anything to the array, allowing it to accept narrower types.

As an example, this would not work:

```js flow-check
const fn = (arr: Array<string | number>) => {
  arr.push(123); // Oops! Array<string> was passed in - now inaccurate
  return arr;
};

const arr: Array<string> = ['abc'];

fn(arr); // Error!
```

but with `ReadonlyArray` you can achieve what you were looking for:

```js flow-check
const fn = (arr: ReadonlyArray<string | number>) => {
  // arr.push(321); NOTE! Since you are using ReadonlyArray<...> you cannot push anything to it
  return arr;
};

const arr: Array<string> = ['abc'];

fn(arr);
```

## Why can't I pass `{a: string}` to a function that takes `{a: string | number}`

This happens because mutable object properties are *invariantly* typed — the property type must match exactly, not just be a subtype. See [Type Variance](./lang/variance.md) for a full explanation of invariance.

The function argument allows `string` values in its field, but in this case Flow prevents the original object from having a `number` written to it.
Within the body of the function you would be able to mutate the object so that the property `a` would receive a `number`, causing the type of the original object to no longer be accurate.

You can fix this error by making the property [covariant](./lang/variance.md#toc-covariance) (read-only): `{readonly a: string | number}`.
This prevents the function body from writing to the property, making it safe to pass more restricted types to the function.

As an example, this would not work:

```js flow-check
const fn = (obj: {a: string | number}) => {
  obj.a = 123; // Oops! {a: string} was passed in - now inaccurate
  return obj;
};

const object: {a: string} = {a: 'str' };

fn(object); // Error!
```

but with a covariant property you can achieve what you were looking for:

```js flow-check
const fn = (obj: {readonly a: string | number}) => {
  // obj.a = 123 NOTE! Since you are using covariant {readonly a: string | number}, you can't mutate it
  return obj;
};

const object: {a: string} = { a: 'str' };

fn(object);
```

## Why can't I refine a union of objects?

If you check whether a property exists with [`in`](./lang/refinements.md#in-checks), an inexact object type may have that property even if it isn't listed. Instead, check a tag with a distinct literal value in each variant. This works even for inexact objects.

Keep the tag and payload on the same object until after the check. If you destructure them first, Flow no longer knows which payload goes with which tag:

Broken example:

```js flow-check
type Action =
  | {type: 'A', payload: string}
  | {type: 'B', payload: number};

// Not OK
const fn = ({type, payload}: Action) => {
  switch (type) {
    case 'A': return payload.length; // Error!
    case 'B': return payload + 10;
  }
}
```

Fixed example:

```js flow-check
type Action =
  | {type: 'A', payload: string}
  | {type: 'B', payload: number};

// OK
const fn = (action: Action) => {
  switch (action.type) {
    case 'A': return action.payload.length;
    case 'B': return action.payload + 10;
  }
}
```

## I got a "Missing type annotation" error. Where does it come from?

Flow requires type annotations at module boundaries to make sure it can scale. To read more about that, check out our [blog post](https://medium.com/flow-type/asking-for-required-annotations-64d4f9c1edf8) about that.

The most common case you'll encounter is when exporting a function or React component. Flow requires you to annotate inputs. For instance in this example, Flow will complain:

```js flow-check
export const add = a => a + 1; // Error
```

Annotate both the parameter and the return type so Flow can [determine the exported signature](./lang/annotation-requirement.md#toc-module-exports):

```js flow-check
export const add = (a: number): number => a + 1;
```

To see how you can annotate exported React components, check out our docs on [HOCs](./react/hoc.md#toc-exporting-wrapped-components).

There are other cases where this happens, and they might be harder to understand. You'll get an error like `Cannot build a typed interface for this module... Cannot determine the type of this call expression. Please provide an annotation`. For instance, you wrote this code:

```js flow-check
const array = ['a', 'b']
export const genericArray = array.map(a => a) // Error
```

Flow cannot determine the public type of this call from the export alone. This is not specific to generic functions: an ordinary call can also require an annotation. By contrast, a simple initializer such as `export const name = 'Alice'` supplies its own type.

You can do that by annotating the exported constant:

```js flow-check
const array = ['a', 'b']
export const genericArray: Array<string> = array.map(a => a)
```

## I'm coming from TypeScript. What's different?

Flow and TypeScript share most of the same syntax, much of the same vocabulary, and a large set of overlapping concepts (conditional and mapped types, `keyof`, `as const`, `unknown`, `Readonly`, generics, and `param is T` type guards). The convergence is largely intentional: Flow's syntax has shifted to align with TypeScript's over the past several years, so if you know TypeScript your intuition will get you most of the way through a Flow program.

Where the two diverge, the divergence is usually a deliberate Flow choice in favor of stronger static guarantees. Flow rejects a number of patterns that TypeScript accepts but that can throw at runtime, silently corrupt values, or cause logic bugs. React is the other notable area where Flow does not mirror TypeScript: Flow ships first-class `component`, `hook`, and `renders` syntax.

See [Flow for TypeScript Users](./flow-vs-typescript.md) for the full comparison, organized in four sections: what transfers cleanly, shared concepts with different rules, Flow-only concepts, and TypeScript-only features.

## See Also {#toc-see-also}

- [Refinements](./lang/refinements.md) — how type narrowing works and when it's invalidated
- [Type Guards](./types/type-guards.md) — custom refinement functions for cases where `typeof` isn't enough
- [Variance](./lang/variance.md) — why containers of subtypes aren't always compatible
- [Generics](./types/generics.md) — understanding generic return types and annotation requirements
- [Annotation Requirement](./lang/annotation-requirement.md) — when and why Flow requires explicit annotations
- [Flow for TypeScript Users](./flow-vs-typescript.md) — full TypeScript-comparison reference
