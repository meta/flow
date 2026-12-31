---
title: Classes
slug: /types/classes
description: "How to type classes in Flow, including class fields, methods, generics, and the relationship between class types and interface types."
---

import {SinceVersion} from '../../components/VersionTags';

JavaScript [classes](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Classes)
in Flow operate both as a value and a type. You can use the name of the class as the type of its instances:

```js flow-check
class MyClass {
  // ...
}

const myInstance: MyClass = new MyClass(); // Works!
```

This is because classes in Flow are [nominally typed](../lang/nominal-structural.md).

This means two classes with identical shapes are not compatible:

```js flow-check
class A {
  x: number;
}
class B {
  x: number;
}
const foo: B = new A(); // Error!
const bar: A = new B(); // Error!
```

You also cannot use an [object type](./objects.md) to describe an instance of a class — Flow reports this as `[class-object-subtyping]` ("Class instances are not subtypes of object types; consider rewriting object type as an interface"):

```js flow-check
class MyClass {
  x: number;
}
const foo: {x: number, ...} = new MyClass(); // Error!
```

You can use [interfaces](./interfaces.md) to accomplish this instead — interfaces accept both plain objects and class instances:

```js flow-check
class A {
  x: number;
}
class B {
  x: number;
}

interface WithXNum {
  x: number;
}

const foo: WithXNum = new A(); // Works!
const bar: WithXNum = new B(); // Works!

const n: number = foo.x; // Works!
```

:::info TypeScript comparison
TypeScript types classes structurally, while Flow types them [nominally](../flow-vs-typescript.md#toc-classes-nominal) — two distinct classes with the same shape are different types. Flow also [preserves an instance method's receiver requirement](../flow-vs-typescript.md#toc-method-extraction) when the method is extracted, while TypeScript drops it. And several TS-only [class syntax extensions](../flow-vs-typescript.md#toc-class-extensions) — parameter properties, access modifiers — are not adopted in Flow, write the equivalent JS instead.
:::

## When to use this {#toc-when-to-use}

Use classes when you need methods, inheritance, or [nominal typing](../lang/nominal-structural.md) — two classes with the same shape are distinct types. When you only need to describe data shape, use [object types](./objects.md). When you need structural compatibility across classes, use [interfaces](./interfaces.md).

## Class Syntax {#toc-class-syntax}

Classes in Flow are just like normal JavaScript classes, but with added types.

### Class Methods {#toc-class-methods}

Just like in [functions](./functions.md), class methods can have annotations for both parameters
(input) and returns (output):

```js flow-check
class MyClass {
  method(value: string): number {
    return 0;
  }
}
```

Also just like regular functions, class methods may have `this` annotations as well.
For instance methods without one, Flow infers the class instance type instead of `unknown`. For static methods,
Flow infers the class type when the method body uses `this`; otherwise it uses `unknown`, which lets the static
method be extracted and called without a receiver. When an explicit `this` parameter is provided, it must be a
[supertype](../lang/subtypes.md) of the class instance type (or class type for static methods).

```js flow-check
class MyClass {
  method(this: interface {x: string}) { /* ... */ } // Error!
}
```

The `this` type can also appear in a method signature — typically as a return type (`add(x: number): this`) for fluent APIs that preserve the subclass type through chained calls. Flow allows `this` only in covariant positions (return types and `readonly` fields); see [The `this` type is restricted to covariant positions](../lang/variance.md#toc-this-covariant) for the input/mutable-field rules and rewrites.

Methods are considered [read-only](../lang/variance.md):

```js flow-check
class MyClass {
  method() {}
}

const a = new MyClass();
a.method = function() {}; // Error!
```

Flow supports [private methods](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Classes/Private_class_fields),
a feature of ES2022. Private methods start with a hash symbol `#`:

```js flow-check
class MyClass {
  #internalMethod(): number {
    return 1;
  }
  publicApi(): number {
    return this.#internalMethod();
  }
}

const a = new MyClass();
a.publicApi() as number; // OK
```

Accessing the private member outside the class is a syntax error:

```js flow-check
class MyClass { #internalMethod(): number { return 1; } }
const a = new MyClass();
a.#internalMethod(); // ERROR: private name outside the class
```

Flow requires return type annotations on methods in most cases.
This is because it is common to reference `this` inside of a method, and `this` is typed as the instance of the class -
but to know the type of the class we need to know the return type of its methods!

```js flow-check
class MyClass {
  foo() { // Error!
    return this.bar();
  }
  bar() { // Error!
    return 1;
  }
}
```
```js flow-check
class MyClassFixed {
  foo(): number { // Works!
    return this.bar();
  }
  bar(): number { // Works!
    return 1;
  }
}
```

### Class Fields (Properties) {#toc-class-fields-properties}

Declare fields in the class body before assigning to them in a method. Flow can infer the type from a field initializer, but assigning to an undeclared field is an error:

```js flow-check
class MyClass {
  method() {
    this.prop = 42; // Error!
  }
}
```

Fields are annotated within the body of the class with the field name followed
by a colon `:` and the type:

```js flow-check
class MyClass {
  prop: number;
  method() {
    this.prop = 42;
  }
}
```

For an optional field, write `prop?: number`. Reading it gives `number | undefined`. Optional fields are enabled by default in Flow 0.349 and later.

Fields added outside of the class definition need to be annotated within the body
of the class:

```js flow-check
function func(x: number): number {
  return x + 1;
}

class MyClass {
  static constant: number;
  static helper: (x: number) => number;
  prop: (x: number) => number;
}
MyClass.helper = func
MyClass.constant = 42
MyClass.prototype.prop = func
```

Flow also supports using the [class properties syntax](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Classes#field_declarations):

```js flow-check
class MyClass {
  prop = 42;
}
```

When using this syntax, you are not required to give it a type annotation. But
you still can if you need to:

```js flow-check
class MyClass {
  prop: number = 42;
}
```

Use [variance modifiers](../lang/variance.md) to restrict access to a field. You can initialize a `readonly` field at its declaration or assign to it in the constructor. Other methods and callers can read it but cannot write to it:

```js flow-check
class MyClass {
  readonly prop: number;

  constructor() {
    this.prop = 1; // Works!
  }

  method() {
    this.prop = 1; // Error!
  }
}

const a = new MyClass();
const n: number = a.prop; // Works!
a.prop = 1; // Error!
```

A `writeonly` field allows writes from methods and callers, but not reads:

```js flow-check
class Sink {
  writeonly value: number;

  reset() {
    this.value = 0; // OK
  }
}

const sink = new Sink();
const current = sink.value; // ERROR: cannot read a write-only field
sink.value = 1; // OK
sink.value = 'one'; // ERROR: expected a number
```

Flow supports [private fields](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Classes/Private_class_fields),
a feature of ES2022. Private fields start with a hash symbol `#`:

```js flow-check
class MyClass {
  #internalValue: number;

  constructor() {
    this.#internalValue = 1;
  }

  publicApi(): number {
    return this.#internalValue;
  }
}

const a = new MyClass();
a.publicApi() as number; // OK
```

Accessing the private member outside the class is a syntax error:

```js flow-check
class MyClass { #internalValue: number = 1; }
const a = new MyClass();
a.#internalValue; // ERROR: private name outside the class
```

### Extending classes and implementing interfaces

You can optionally `extend` one other class:

```js flow-check
class Base {
  x: number;
}

class MyClass extends Base {
  y: string;
}
```

And also implement multiple [interfaces](./interfaces.md):

```js flow-check
interface WithXNum {
  x: number;
}
interface Readable {
  read(): string;
}

class MyClass implements WithXNum, Readable {
  x: number;
  read(): string {
    return String(this.x);
  }
}
```

You don't need to `implement` an interface to be a subtype of it, but doing so enforces that your class meets the requirements:

```js flow-check
interface WithXNum {
  x: number;
}

class MyClass implements WithXNum { // Error!
}
```

The right-hand side of `implements` and `extends` is constrained — see [Common Issues](#toc-cannot-implement) below.

### Abstract classes and members <SinceVersion version="0.349" byDefault /> {#toc-abstract-classes}

An `abstract` class is a base class that you cannot instantiate directly. Besides ordinary implemented members, it can declare `abstract` fields and methods, which every concrete subclass must implement.

```js flow-check
abstract class Animal {
  abstract name: string;
  abstract makeSound(): string;

  describe(): string {
    return this.name + ' says ' + this.makeSound();
  }
}

class Dog extends Animal {
  name: string = 'Rex';
  makeSound(): string {
    return 'woof';
  }
}

function introduce(animal: Animal): string {
  return animal.describe(); // OK
}

introduce(new Dog()); // OK
new Animal(); // Error!
```

An abstract class name still works as the type of its instances, so an `Animal` annotation accepts an instance of any subclass. An abstract field has a type annotation but no initializer. An abstract method has a signature but no body. You can declare `abstract` members only inside an `abstract` class.

A subclass that isn't abstract must implement every abstract field and method it inherits:

```js flow-check
abstract class Animal {
  abstract name: string;
  abstract makeSound(): string;
}

class Cat extends Animal { // Error! `makeSound` is not implemented
  name: string = 'Tom';
}

class Mute extends Animal { // Error! `name` is not implemented
  makeSound(): string {
    return '';
  }
}
```

An abstract subclass can leave inherited obligations to its own subclasses and add new ones. A concrete class can satisfy an obligation with an implementation it inherits from an intermediate class. Like any abstract class, an abstract subclass cannot be instantiated:

```js flow-check
abstract class Shape {
  abstract area(): number;
  abstract label(): string;
}

abstract class Polygon extends Shape {
  abstract sides(): number;
  label(): string {
    return String(this.sides()) + '-sided polygon';
  }
}

class Square extends Polygon { // OK: inherits `label` from `Polygon`
  area(): number {
    return 1;
  }
  sides(): number {
    return 4;
  }
}

class UnitSquare extends Square {} // OK: inherits every implementation

class Triangle extends Polygon { // Error! `area` is not implemented
  sides(): number {
    return 3;
  }
}

new UnitSquare().label() as string; // OK
new Polygon(); // Error!
```

Because an abstract member has no implementation, you cannot access it through `super`, even from a subclass that implements it. Concrete inherited members are still available through `super`:

```js flow-check
abstract class Logger {
  abstract write(message: string): void;
  log(message: string): void {
    this.write('[log] ' + message);
  }
}

class ConsoleLogger extends Logger {
  write(message: string): void {
    console.log(message);
  }
  info(message: string): void {
    super.log(message); // OK
    super.write(message); // Error!
  }
}
```

Abstract classes and members are ordinary class syntax, so you can use them in regular source files. Declaration files and [library definitions](../libdefs/creation.md) can also use `declare abstract class`. When types are stripped, `abstract` modifiers and abstract members are removed like other type annotations, so Flow enforces these rules only during type checking.

An abstract member must be a public instance member that a subclass can implement, so you cannot combine `abstract` with `static` or with a `#private` name.

:::info TypeScript comparison
Abstract classes and members follow TypeScript's model of an abstract base class. Classes are still [nominally typed](../lang/nominal-structural.md) in Flow. An implementation must also be compatible with the abstract member's type: for example, an implementation of `abstract m(x: string | number): void` cannot narrow its parameter to `string`.
:::

#### Adoption {#toc-abstract-classes-adoption}

Abstract classes and members are enabled by default in Flow 0.349 and later. In Flow 0.348, set `experimental.tslib_syntax=true` under `[options]` in `.flowconfig`.

For parsing and formatting, use `flow-parser` 0.339.0+ and [Prettier 3.10.0+](../tools/prettier.md) with its built-in `flow` parser.

### Overriding class members <SinceVersion version="0.349" byDefault /> {#toc-override}

Use `override` to state that a member replaces an inherited member. Flow checks for that name in the superclass chain. This catches stale overrides when you rename or remove a base-class member:

```js flow-check
class Animal {
  speak(): string {
    return '...';
  }
}

class Pet extends Animal {}

class Dog extends Pet {
  override speak(): string { // OK: inherited through `Pet`
    return 'woof';
  }
  override bark(): string { // Error! No inherited `bark`
    return 'woof';
  }
}

new Dog().speak() as string; // OK
```

The target comes from `extends`, not `implements`: satisfying an interface does not make its members override targets. A class with no superclass cannot use `override`.

You can mark fields and getters/setters as well as methods:

```js flow-check
class Counter {
  count: number = 0;
  get label(): string {
    return String(this.count);
  }
  set label(value: string): void {
    this.count = Number(value);
  }
}

class NamedCounter extends Counter {
  override count: number = 1; // OK
  override get label(): string {
    return 'Count: ' + String(this.count);
  }
  override set label(value: string): void {
    this.count = Number(value);
  }
}

new NamedCounter().label as string; // OK
```

For static members, write `static override`. Static and instance members are checked separately, so an inherited instance member cannot satisfy a static override (or vice versa):

```js flow-check
class Animal {
  static describe(): string {
    return 'animal';
  }
  speak(): string {
    return '...';
  }
}

class Dog extends Animal {
  static override describe(): string { // OK
    return 'dog';
  }
  static override speak(): string { // Error! `speak` is an instance member
    return 'woof';
  }
}

Dog.describe() as string; // OK
```

`override` does not relax inherited type compatibility. A method must accept every input its inherited signature accepts. Flow therefore rejects narrowing a parameter from `string | number` to `string`:

```js flow-check
class Formatter {
  format(value: string | number): string {
    return String(value);
  }
}

class StringFormatter extends Formatter {
  override format(value: string): string { // Error! Cannot narrow the parameter
    return value.toUpperCase();
  }
}

class UppercaseFormatter extends Formatter {
  override format(value: string | number): string { // OK
    return String(value).toUpperCase();
  }
}
```

In an [abstract subclass](#toc-abstract-classes), `abstract override` redeclares an inherited member as an obligation without implementing it. Write the modifiers in that order:

```js flow-check
abstract class Animal {
  abstract speak(): string;
}

abstract class Pet extends Animal {
  abstract override speak(): string; // OK: still an obligation
}

class Dog extends Pet {
  override speak(): string {
    return 'woof';
  }
}

new Dog().speak() as string; // OK
```

Constructors cannot have an `override` modifier: `override constructor()` is a parse error. Each class gives a `#private` member its own identity, so a private member cannot override one in a superclass, even if their names have the same spelling.

Flow removes `override` when types are stripped, just like other type-only modifiers. It does not change runtime dispatch.

By default, you can leave concrete overrides unmarked. To require explicit modifiers, enable [`no_implicit_override=true`](../config/options.md#toc-no-implicit-override).

Implementations of inherited abstract members and ambient `declare class` bodies are exempt from that requirement. Flow still checks explicit `override` modifiers in those cases.

:::info TypeScript comparison
Use `override` to catch refactoring mistakes, as you would in TypeScript. Flow's `no_implicit_override` corresponds to TypeScript's `noImplicitOverride`, but the languages differ in their compatibility and ambient rules. Flow rejects method parameter narrowing and exempts the cases described above from the explicit-modifier requirement.
:::

#### Adoption {#toc-override-adoption}

The `override` modifier is enabled by default in Flow 0.349 and later. In Flow 0.348, set `experimental.tslib_syntax=true` under `[options]` in `.flowconfig`.

For parsing and formatting, use `flow-parser` 0.339.0+ and [Prettier 3.10.0+](../tools/prettier.md) with its built-in `flow` parser.

### Class Constructors {#toc-class-fields-constructors}

You can initialize your class properties in class constructors:

```js flow-check
class MyClass {
  foo: number;

  constructor() {
    this.foo = 1;
  }
}
```

You must first call `super(...)` in a derived class before you can access `this` and `super`:

```js flow-check
class Base {
  bar: number;
}

class MyClass extends Base {
  foo: number;

  constructor() {
    this.foo; // Error
    this.bar; // Error
    super.bar; // Error
    super();
    this.foo; // OK
    this.bar; // OK
    super.bar; // OK
  }
}
```

By default, Flow doesn't require every instance property to be initialized. Enable the [`uninitialized-instance-property` lint](../linting/rule-reference.md#toc-uninitialized-instance-property) to catch missing assignments like the one to `bar` below. With the lint off, Flow accepts this code even though `this.bar` is `undefined` at runtime:

```js flow-check
class MyClass {
  foo: number;
  bar: number;

  constructor() {
    this.foo = 1;
  }

  useBar() {
    this.bar as number; // No errors.
  }
}
```

### Class Generics {#toc-class-generics}

Classes can also have their own [generics](./generics.md):

```js flow-check
class MyClass<A, B, C> {
  property: A;
  method(val: B): C {
    throw new Error();
  }
}
```

Class generics are [parameterized](./generics.md#toc-parameterized-generics).
When using a class as a type, supply an argument for each parameter without a [default](./generics.md#toc-adding-defaults-to-parameterized-generics). Here all three arguments are required:

```js flow-check
class MyClass<A, B, C> {
  constructor(arg1: A, arg2: B, arg3: C) {
    // ...
  }
}

const val: MyClass<number, boolean, string> = new MyClass(1, true, 'three');
```

## Classes in annotations {#toc-classes-in-annotations}

When you use the name of your class in an annotation, it means an _instance_ of your class:

```js flow-check
class MyClass {}

const b: MyClass = new MyClass(); // Works!
const a: MyClass = MyClass; // Error!
```

For a class `C`, an annotation of `C` describes an instance. Use [`typeof C`](./typeof.md) to refer to the type of that specific class value. The type [`Class<C>`](./utilities.md#toc-class) describes a class value associated with the instance type `C`.

If you only need the construction parameters and result, use a [constructor type](./functions.md#toc-constructor-types) `new (...) => C`. This annotation does not include static members:

```js flow-check
class Item {
  static category: string = 'inventory';
  name: string;
  constructor(name: string) {
    this.name = name;
  }
}

const specific: typeof Item = Item; // OK
const classValue: Class<Item> = Item; // OK
const C: new (name: string) => Item = Item; // OK
specific.category as string; // OK
new C('book').name as string; // OK
C.category; // Error! The constructor signature does not include static members
```

For values that may be abstract classes, use an [abstract constructor type](./functions.md#toc-abstract-constructor-types). Unlike a concrete constructor type, it does not let you construct an instance.

## Common Issues {#toc-common-issues}

### Extracting methods {#toc-method-extraction}

Flow allows you to extract an instance method as a function value, but preserves the method's receiver requirement. Calling the extracted function without a receiver is therefore an error: at runtime `this` would be `undefined`, so any `this.field` access would crash.

```js flow-check
class Counter {
  count: number = 0;
  increment(): number { return ++this.count; }
}
const counter = new Counter();
const tick = counter.increment; // Works: `tick` retains its receiver requirement
tick(); // ERROR: the required receiver is missing
```

Destructuring behaves the same way:

```js flow-check
class MyClass { method() {} }
const a = new MyClass();
const {method} = a; // Works!
method(); // Error: the required receiver is missing
```

Keep the call bound (`counter.increment()`), bind the method to its original receiver (`counter.increment.bind(counter)`), or wrap it with an arrow (`const tick = () => counter.increment()`).

Instance methods retain a receiver requirement even when their bodies do not reference `this`. An unannotated static method retains one only when its body uses `this`; an explicit `this` parameter always applies.

Method shorthand on a plain [object type](./objects.md#toc-object-methods) has no implicit receiver type, so such methods can be extracted and called directly unless they declare an explicit `this` parameter. Object-literal methods that reference `this` retain their receiver requirement just like class methods and cannot flow into a plain object type's unannotated method shorthand.

### Rebinding `this` with `call`, `apply` and `bind` {#toc-this-rebinding}

`call`, `apply` and `bind` cannot safely accept a receiver merely because its type is compatible. A subclass method can rely on a more specific `this` than is visible at the call site:

```js flow-check
class X {
  x: string = 'x';
  foo(this: X): string { return this.x; }
}

class Y extends X {
  y: string = 'y';
  override foo(this: Y): string { return this.y; }
}

const x: X = new Y(); // OK: Y is a subtype of X
x.foo.call(x); // OK: the original receiver
x.foo.call(new X()); // ERROR: a different receiver
```

At runtime, `x.foo` is `Y.prototype.foo`, so rebinding it to `new X()` would evaluate `this.y` on an object with no `y`. Flow therefore only lets `call`, `apply` and `bind` re-supply the receiver from which the method was read. A different receiver reports `invalid-this-arg`:

```js flow-check
type Counter = {
  count: number,
  increment(this: Counter): number,
};

declare const counter: Counter;
declare const other: Counter;

counter.increment.call(counter); // Works
counter.increment.call(other); // ERROR: [invalid-this-arg]
```

### What can a class implement or an interface extend? {#toc-cannot-implement}

A class can implement an interface, but not another class. An interface can [extend an interface or a class](./interfaces.md#toc-extending-interfaces). Neither clause accepts a plain object type alias:

- `class C implements ObjType` errors with `[cannot-implement]` ("…is not an interface").
- `interface I extends ObjType` errors with `[incompatible-use]` ("…is not inheritable").

If a utility such as `Pick` produces an object type, declare an interface with the members you need instead.

## See Also {#toc-see-also}

- [Interfaces](./interfaces.md) — structural typing for classes, allowing different classes to be used interchangeably
- [Nominal & Structural Typing](../lang/nominal-structural.md) — why classes are compared by name, not shape
- [Generics](./generics.md) — parameterized types, used with classes, functions, and type aliases
- [Variance](../lang/variance.md) — controlling read-only and write-only properties
- [Utility Types](./utilities.md) — `Class<T>` for referring to the class type itself (not instances)
