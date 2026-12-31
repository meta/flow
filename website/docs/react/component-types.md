---
title: Component Types
slug: /react/component-types
description: "How to use Component Types to describe the type of a React component, useful for library definitions and higher-order components."
---

Component Types have syntax similar to our runtime [Component Syntax](./component-syntax.md) to make it easy to describe
the type of a component. Component Types are most useful for writing library definitions.

## Specifying Props
To declare a Component Type you can use the `component` keyword and list out the props your component expects.

```js flow-check
import * as React from 'react';

type ComponentType = component(numberProp: number, optionalProp?: string);

declare const Component: ComponentType;

<Component numberProp={3} />; // OK! optionalProp is optional
```

Like [Component Syntax](./component-syntax.md#rest-parameters), Component Types also accept a rest parameter:
```js flow-check
import * as React from 'react';

type StarProps = {color: string, size: number};

// The ...StarProps rest parameter spreads in every prop of StarProps, so
// BlueStarType accepts specificProp plus color and size.
type BlueStarType = component(specificProp: string, ...StarProps);
```

The rest parameter can also use an [interface](../types/interfaces.md). JSX callers must supply inherited methods as well as required fields. Flow infers the callback parameter from the method signature and makes the component's props read-only:

```js flow-check
import * as React from 'react';

interface Base {
  onChange(value: number): void;
}
interface Props extends Base {
  value: number;
}

component Input(...props: Props) {
  return props.value;
}

const Field: component(...Props) = Input;
<Field value={1} onChange={n => { n.toFixed(); }} />; // OK: n is a number
<Field value={1} onChange={n => { n.toUpperCase(); }} />; // ERROR
<Field value={1} />; // ERROR: missing onChange

declare const props: React.ComponentProps<typeof Input>;
props.value = 2; // ERROR: read-only
```

A component type can include `ref` in its [rest props](./component-syntax.md#ref-parameters) or declare it explicitly. In a component implementation, forwarding `ref` through rest props requires React 19. When targeting React 18, declare `ref` explicitly on the component so the transform can generate a `React.forwardRef` wrapper.

Here's a component type with an explicit `ref` prop:

```js flow-check
import * as React from 'react';
import {useRef} from 'react';

type ComponentWithRef = component(someProp: number, ref: React.RefSetter<number>);

declare const Component: ComponentWithRef;

component Example() {
    const ref = useRef<number | null>(null);
    return <Component someProp={42} ref={ref}/>;
}
```
## Specifying Render Types

You can also specify the [Render Type](./render-types.md) for your component just like you can with
[Component Syntax](./render-types.md#basic-behavior)

```js flow-check
import * as React from 'react';

component Foo() { return null }
type ComponentWithRenders = component() renders Foo;

declare const Component: ComponentWithRenders;
<Component /> as renders Foo; // OK!
```

## Polymorphic Component Types

You can also write polymorphic Component Types, which is helpful for declaring "transparent" components:

```js flow-check
import * as React from 'react';

declare const TransparentComponent: component<T extends React.Node>(children: T) renders T;

component Example() { return null }

const element: renders Example = (
    <TransparentComponent>
        <Example />
    </TransparentComponent>
); // OK!
```

## Annotating Components with Component Types

Here's how you can describe the type of a Component Syntax component using a Component Type:
```js flow-check
import * as React from 'react';

component Foo() { return null }

component Example(someProp: number, ref: React.RefSetter<number>) renders Foo {
    return <Foo />;
}

Example as component(someProp: number, ref: React.RefSetter<number>) renders Foo; // OK!


component PolymorphicExample<T extends React.Node>(children: T) renders T {
    return children;
}

PolymorphicExample as component<T extends React.Node>(children: T) renders T; // OK!
```

## See Also {#toc-see-also}

- [Generics](../types/generics.md) — generic type parameters used in component type signatures
- [Library Definitions](../libdefs/index.md) — declaring component types in library definition files
