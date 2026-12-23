/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow
 */

declare global {
  /**
   * A UI node that can be rendered by React. React can render most primitives in
   * addition to elements and arrays of nodes.
   */
  declare type React$Node =
    | undefined
    | null
    | boolean
    | number
    | string
    | ExactReactElement_DEPRECATED<any>
    | React$Portal
    | Iterable<?React$Node>;

  // Libdefs can add statics to every component by declaring an interface of the same name.
  declare interface React$AbstractComponentStatics {
    displayName?: ?string;
    // This is only on function components, but trying to access name when
    // displayName is undefined is a common pattern.
    name?: ?string;
  }

  /**
   * The type of an element in React. A React element may be a:
   *
   * - String. These elements are intrinsics that depend on the React renderer
   *   implementation.
   * - React component. See `ComponentType` for more information about its
   *   different variants.
   */
  declare type React$ElementType =
    | string
    | component(...empty);

  /**
   * Type of a React element. React elements are commonly created using JSX
   * literals, which desugar to React.createElement calls (see below).
   *
   * The internal structure of React.Element is intentionally omitted to
   * discourage React.Element inspection.
   *
   * See https://react.dev/reference/react/Children#alternatives for alternatives.
   *
   * @deprecated You should not require very specific React elements.
   * Use React.Node, React.MixedElement, or [render types](https://flow.org/en/docs/react/render-types/) instead.
   */
  declare opaque type ExactReactElement_DEPRECATED<out ElementType extends React$ElementType, out P = React.ComponentProps<ElementType>>: {...};

  /**
   * A type that should be used as the arguments of a render type.
   * Referencing nominal components in type positions will produce this type.
   *
   * e.g.
   * ```flow
   * declare component Foo();
   *
   * type T1 = renders Foo;
   * // Desugars to
   * type T1 = renders React$RendersExactly<typeof Foo>;
   * ```
   */
  declare opaque type React$RendersExactly<out ElementType extends React$ElementType>: React$Node;

  /**
   * The type of the key that React uses to determine where items in a new list
   * have moved.
   */
  declare type React$Key = string | number | bigint;

  declare opaque type React$RefObject<T>: { current: T }

  /**
   * A React portal node. The implementation of the portal node is hidden to React
   * users so we use an opaque type.
   */
  declare opaque type React$Portal;

  /**
   * Intentionally fully opaque to ban direct calls to `React.createElement`.
   * Use JSX instead.
   * @see https://react.dev/blog/2024/04/25/react-19-upgrade-guide#new-jsx-transform-is-now-required
   */
  declare opaque type React$CreateElement;

  type React$CloneElement =
    & (<C extends keyof React$JSXIntrinsicElements, E extends ExactReactElement_DEPRECATED<C>>(
      element: E,
      props?: ?Partial<React$JSXIntrinsicElements[C]>,
      ...children: ReadonlyArray<React$Node>
    ) => E)
    & (<Props, E extends ExactReactElement_DEPRECATED<component(...empty) | string, Props>>(
      element: E,
      props?: ?Partial<Readonly<{...$Exact<NoInfer<Props>>, key: React$Key}>>,
    ) => E)
    & (<Props, E extends ExactReactElement_DEPRECATED<component(...empty) | string, Props>>(
      element: E,
      props: ?Partial<Readonly<{...$Exact<NoInfer<Props>>, key: React$Key}>>,
      children: NoInfer<Props>['children']
    ) => E)
    & (<Props, E extends ExactReactElement_DEPRECATED<component(...empty) | string, Props>>(
      element: E,
      props: ?Partial<Readonly<{...$Exact<NoInfer<Props>>, key: React$Key}>>,
      firstChild: NoInfer<Props>['children'][0],
      secondChild: NoInfer<Props>['children'][1],
      ...restChildren: NoInfer<Props>['children'] extends [readonly first: unknown, readonly second: unknown, ...infer Rest] ? Rest : NoInfer<Props>['children']
    ) => E);

  declare type React$JSXIntrinsicElements = globalThis.React.JSX.IntrinsicElements;
}

declare type MaybeCleanUpFn = void | (() => void);

declare const UNDEFINED_VOID_ONLY: unique symbol;
declare type VoidOrUndefinedOnly = void | {[UNDEFINED_VOID_ONLY]: never};

export = React;
export as namespace React;

declare namespace React {
  type ComponentType<in P extends interface {}> = component(...P);
  type PropsOf<E extends string | MixedElement | React$RendersExactly<React$ElementType>> = E extends ExactReactElement_DEPRECATED<infer C extends React$ElementType> ? ComponentProps<C> : E extends React$RendersExactly<infer C extends React$ElementType> ? ComponentProps<C> : (E extends string ? ComponentProps<E> : empty);
  type PropOf<E extends string | MixedElement | React$RendersExactly<React$ElementType>, K extends string> = PropsOf<E>[K]
  type RefOf<E extends keyof React$JSXIntrinsicElements | MixedElement | React$RendersExactly<React$ElementType>> = E extends ExactReactElement_DEPRECATED<infer C extends keyof React$JSXIntrinsicElements | component(...empty)> ? ElementRef<C> : E extends React$RendersExactly<infer C extends keyof React$JSXIntrinsicElements | component(...empty)> ? ElementRef<C> : (E extends keyof React$JSXIntrinsicElements ? ElementRef<E> : empty);
  /**
   * @flowCustomError
   */
  type MixedElement = ExactReactElement_DEPRECATED<React$ElementType, unknown>;
  type ElementType = React$ElementType;

  type Key = React$Key;

  /**
   * The type of the `ref` prop on forwardRef components and the ref argument
   * for useImperativeHandle.
   */
  type RefSetter<in T> =
    | { writeonly current: T | null, ... }
    | ((instance: T | null) => void | (() => void))
    | null
    | undefined;
  /**
   * The instance that a `ref` on `<Fragment>` receives. Renderers declare its
   * members by merging into this interface.
   */
  interface FragmentInstance {}
  type Node = React$Node;
  /**
   * The type of a React Context.  React Contexts are created by calling
   * createContext() with a default value.
   */
  declare opaque type Context<T>:
  component<Renders extends React$Node = React$Node>(value: T, children?: Renders, ...{...}) renders Renders
  & {
    Provider: component<Renders extends React$Node = React$Node>(value: T, children?: Renders, ...{...}) renders Renders,
    Consumer: React.ComponentType<{ readonly children: (value: T) => ?React$Node, ... }>,
    // Optional, user-specified value for custom display label in React DevTools.
    displayName?: string,
    ...
  }
  type Portal = React$Portal;

  type ElementRef<C extends keyof React$JSXIntrinsicElements | component(...empty)> =
    C extends empty ? any :
    C extends component(...infer Props extends interface {})
      ? ('ref' extends keyof Props
        ? (Props extends interface {readonly ref?: RefSetter<infer I>} ? I : unknown)
        : undefined
      ) :
    C extends keyof React$JSXIntrinsicElements
      ? ('ref' extends keyof React$JSXIntrinsicElements[C]
        ? (React$JSXIntrinsicElements[C] extends {readonly ref?: RefSetter<infer I>, ...} ? NonNullable<I> : unknown)
        : undefined
      )
      : empty;

  type InexactPartial<T> = {[K in keyof T]?: T[K] | undefined};

  /**
   * Any prop that has a default prop becomes optional, but its type is unchanged.
   * Undeclared default props are augmented into the resulting allowable attributes.
   * If declared props have indexed properties, ignore default props entirely as keyof gets widened.
   * The result is exact if and only if the declared props are exact.
   * Wrap in an outer-level conditional type to allow distribution over props that are unions.
   */
  type Defaultize<P extends interface {}, D extends interface {}> = P extends any
    ? string extends keyof P
      ? P
      : P extends ExactObjectType
        ? {
            ...Pick<P, Exclude<keyof P, keyof D>>,
            ...InexactPartial<Pick<P, Extract<keyof P, keyof D>>>,
            ...InexactPartial<Pick<D, Exclude<keyof D, keyof P>>>,
          }
        : {
            ...Pick<P, Exclude<keyof P, keyof D>>,
            ...InexactPartial<Pick<P, Extract<keyof P, keyof D>>>,
            ...InexactPartial<Pick<D, Exclude<keyof D, keyof P>>>,
            ...
          }
    : empty;

  type ReactManagedAttributes<C, P extends interface {}> = Readonly<C extends {defaultProps: infer D extends interface {}, ...} ? Defaultize<P, D> : P>;

  type ChildrenArray<out T> = ReadonlyArray<ChildrenArray<T>> | T;
  type ReactSetStateFunction<S> = (value: ((prevState: S) => S) | S) => void;
  type RefObject<T> = React$RefObject<T>;
  type Interaction = {
    name: string,
    timestamp: number,
    ...
  };

  declare namespace JSX {
    type Element = ReactElement<any, any>;
    type ElementType = React$ElementType;
    interface ElementClass {
      render(): React$Node;
    }
    interface ElementAttributesProperty {
      props: {...};
    }
    interface ElementChildrenAttribute {
      children: {...};
    }
    type IntrinsicAttributes = Attributes;
    type IntrinsicClassAttributes<T> = ClassAttributes<T>;
    type LibraryManagedAttributes<C, P> = P extends interface {} ? ReactManagedAttributes<C, P> : P;
  }

  // TS compat: core types
  /**
   * @deprecated TypeScript compatibility alias. Use `React.Node` instead.
   */
  type ReactNode = React$Node;
  /**
   * Represents a JSX element.
   */
  type ReactElement<out P = unknown, out T extends React$ElementType = React$ElementType> = ExactReactElement_DEPRECATED<T, P>;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ReactElement<P, React.FunctionComponent<P>>` instead.
   */
  type FunctionComponentElement<P extends interface {}> = ReactElement<P, FunctionComponent<P>>;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ReactElement<P, string>` instead.
   */
  type DetailedReactHTMLElement<out P extends HTMLAttributes<T>, out T> = ReactElement<P, HTMLElementType>;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.Portal` instead.
   */
  type ReactPortal = React$Portal;
  /**
   * @deprecated TypeScript compatibility alias. Use `string | number` instead.
   */
  type ReactText = string | number;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ReactInstance = any;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type JSXElementConstructor<in P extends interface {} = {...}> = component(...P);

  // TS compat: component types
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type FC<in P extends interface {} = {...}> = component(...P);
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type FunctionComponent<in P extends interface {} = {...}> = component(...P);
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type ComponentClass<in P extends interface {} = {...}, S = any> = component(...P);
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type ForwardRefExoticComponent<in P extends interface {} = {...}> = component(...P);
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type NamedExoticComponent<in P extends interface {} = {...}> = component(...P);
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type ExoticComponent<in P extends interface {} = {...}> = component(...P);
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type MemoExoticComponent<T extends ComponentType<any>> = component(...ComponentProps<T>);
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentType` instead.
   */
  type LazyExoticComponent<T extends ComponentType<any>> = component(...ComponentProps<T>);
  /**
   * The props accepted by a component or JSX intrinsic, including its ref prop.
   */
  type ComponentProps<T extends React$ElementType> = T extends component(...infer Props extends interface {}) ? Props : T extends (infer K extends keyof React$JSXIntrinsicElements) ? React$JSXIntrinsicElements[K] : empty;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ComponentProps` instead.
   */
  type ComponentPropsWithRef<T extends React$ElementType> = ComponentProps<T>;
  /**
   * @deprecated TypeScript compatibility alias. Use `Omit<React.ComponentProps<T>, 'ref'>` instead.
   */
  type ComponentPropsWithoutRef<T extends React$ElementType> = PropsWithoutRef<ComponentProps<T>>;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type CustomComponentPropsWithRef<T extends ComponentType<any>> = ComponentPropsWithRef<T>;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type PropsWithChildren<out P = {...}> = P & {children?: React$Node, ...};
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type PropsWithoutRef<P> = P extends interface {} ? ('ref' extends keyof P ? Omit<P, 'ref'> : P) : P;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type PropsWithRef<P> = P;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.ElementRef` instead.
   */
  type ComponentRef<T extends keyof React$JSXIntrinsicElements | component(...empty)> = ElementRef<T>;

  // TS compat: ref & attribute types
  /**
   * @deprecated TypeScript compatibility alias. Use `React.RefSetter` instead.
   */
  type Ref<in T> = RefSetter<T>;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.RefSetter` instead.
   */
  type LegacyRef<in T> = Ref<T>;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.RefSetter` instead.
   */
  type ForwardedRef<in T> = RefSetter<T>;
  /**
   * @deprecated TypeScript compatibility alias. Use `React.RefSetter` instead.
   */
  type RefCallback<in T> = (instance: T | null) => void | (() => void);
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type RefAttributes<T> = { ref?: RefSetter<T>, ...};
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ClassAttributes<T> = RefAttributes<T>;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type Attributes = { key?: React$Key | null | undefined, ...};
  /**
   * @deprecated TypeScript compatibility alias. Use `React.RefObject` instead.
   */
  type MutableRefObject<T> = { current: T, ... };
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ForwardRefRenderFunction<out T, in P = {...}> = (props: P, ref: RefSetter<T>) => React$Node;

  // TS compat: context types
  /**
   * @deprecated TypeScript compatibility alias. Prefer `React.Context<T>` for the context
   * object; this type represents only the provider component.
   */
  type Provider<in T> = component(value: T, children?: React$Node);
  /**
   * @deprecated TypeScript compatibility alias. Prefer `React.Context<T>` for the context
   * object; this type represents only the consumer component.
   */
  type Consumer<out T> = component(children: (value: T) => React$Node);
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ProviderExoticComponent<in P extends interface {}> = ExoticComponent<P>;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ContextType<C extends Context<any>> = C extends Context<infer T> ? T : empty;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ProviderProps<T> = {value: T, children?: React$Node, ...};
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ConsumerProps<T> = {
    children: (value: T) => React$Node,
    ...
  };
  type FragmentProps = {
    children?: React$Node | undefined,
    ref?: RefSetter<FragmentInstance> | undefined,
    ...
  };
  type SuspenseProps = {
    children?: React$Node | undefined,
    fallback?: React$Node,
    name?: string | undefined,
    ...
  };

  type ActivityProps = {
    mode?: "hidden" | "visible" | undefined,
    name?: string | undefined,
    children: React$Node,
    ...
  };
  type ProfilerOnRenderCallback = (
    id: string,
    phase: "mount" | "update" | "nested-update",
    actualDuration: number,
    baseDuration: number,
    startTime: number,
    commitTime: number,
  ) => void;
  type ProfilerProps = {
    id: string,
    onRender: ProfilerOnRenderCallback,
    children?: React$Node | undefined,
    ...
  };

  // TS compat: lifecycle types
  type ComponentState = any;
  type GetDerivedStateFromProps<P, S> = (nextProps: Readonly<P>, prevState: S) => Partial<S> | null;
  type GetDerivedStateFromError<P, S> = (error: any) => Partial<S> | null;
  interface StaticLifecycle<P, S> {
    getDerivedStateFromProps?: GetDerivedStateFromProps<P, S> | undefined;
    getDerivedStateFromError?: GetDerivedStateFromError<P, S> | undefined;
  }
  interface NewLifecycle<P, S, SS> {
    getSnapshotBeforeUpdate?(prevProps: Readonly<P>, prevState: Readonly<S>): SS | null;
    componentDidUpdate?(prevProps: Readonly<P>, prevState: Readonly<S>, snapshot?: SS): void;
  }
  interface DeprecatedLifecycle<P, S> {
    componentWillMount?(): void;
    UNSAFE_componentWillMount?(): void;
    componentWillReceiveProps?(nextProps: Readonly<P>, nextContext: any): void;
    UNSAFE_componentWillReceiveProps?(nextProps: Readonly<P>, nextContext: any): void;
    componentWillUpdate?(nextProps: Readonly<P>, nextState: Readonly<S>, nextContext: any): void;
    UNSAFE_componentWillUpdate?(nextProps: Readonly<P>, nextState: Readonly<S>, nextContext: any): void;
  }
  interface ComponentLifecycle<P, S, SS = any> extends NewLifecycle<P, S, SS>, DeprecatedLifecycle<P, S> {
    componentDidMount?(): void;
    shouldComponentUpdate?(nextProps: Readonly<P>, nextState: Readonly<S>, nextContext: any): boolean;
    componentWillUnmount?(): void;
    componentDidCatch?(error: Error, errorInfo: ErrorInfo): void;
  }

  // TS compat: hook/misc types
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type Dispatch<in A> = (action: A) => void;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type DispatchWithoutAction = () => void;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type AnyActionArg = Readonly<[action?: any]>;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type Reducer<S, A> = (prevState: S, action: A) => S;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ReducerWithoutAction<S> = (prevState: S) => S;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ReducerState<R extends Reducer<any, any>> = R extends Reducer<infer S, any> ? S : empty;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type SetStateAction<S> = S | ((prevState: S) => S);
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type DependencyList = ReadonlyArray<unknown>;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type EffectCallback = () => void | (() => void);
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ErrorInfo = {componentStack?: string | null, ...};
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ValidationMap<T> = {[key: string]: any, ...};
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type WeakValidationMap<T> = {[key: string]: any, ...};
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type TransitionFunction = () => void | Promise<void>;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type TransitionStartFunction = (callback: TransitionFunction) => void;
  /**
   * @deprecated TypeScript compatibility alias.
   */
  type ActionDispatch<in ActionArg extends AnyActionArg> = (...args: ActionArg) => void;

  /**
   * `act` makes sure updates are applied before making test assertions
   *
   * @see https://react.dev/reference/react/act
   */
  declare function act(callback: () => VoidOrUndefinedOnly): void;
  declare function act<T>(callback: () => T | Promise<T>): Promise<T>;

  /**
   * `captureOwnerStack` reads the current Owner Stack in development and returns
   * it as a string if available.
   *
   * @see https://react.dev/reference/react/captureOwnerStack
   */
  declare function captureOwnerStack(): string | null;

  declare const version: string;

  /**
   * `memo` lets you skip re-rendering a component when its props are unchanged.
   *
   * @see https://react.dev/reference/react/memo
   */
  declare function memo<Config extends interface {}, Renders extends React.Node = React.Node>(
    component: component(...Config) renders Renders,
    equal?: (prevProps: Config, nextProps: Config) => boolean,
  ): component(...Config) renders Renders;

  /**
   * `lazy` lets you defer loading component’s code until it is rendered for
   * the first time.
   *
   * @see https://react.dev/reference/react/lazy
   */
  declare function lazy<Config extends interface {}, Renders extends React.Node = React.Node>(
    component: () => Promise<
      Readonly<{
        default: component(...Config) renders Renders,
        ...
      }>,
    >,
  ): component(...Config) renders Renders;

  /**
   * `createContext` lets you create a context that components can provide or read.
   *
   * @see https://react.dev/reference/react/createContext
   */
  declare function createContext<T>(
    defaultValue: T,
  ): React.Context<T>;

  /**
   * `createElement` lets you create a React element.
   * It serves as an alternative to writing JSX.
   *
   * @see https://react.dev/reference/react/createElement
   */
  declare const createElement: React$CreateElement;

  /**
   * Using cloneElement is uncommon and can lead to fragile code.
   * [See common alternatives](https://react.dev/reference/react/cloneElement#alternatives)
   *
   * @see https://react.dev/reference/react/cloneElement
   */
  declare const cloneElement: React$CloneElement;

  /**
   * `createRef` creates a ref object which can contain arbitrary value.
   *
   * `createRef` is mostly used for class components.
   * Function components typically rely on `useRef` instead.
   *
   * @see https://react.dev/reference/react/createRef
   */
  declare function createRef<T>(
  ): React$RefObject<T | null>;

  /**
   * `isValidElement` checks whether a value is a React element.
   *
   * It is very uncommon to need isValidElement.
   * It’s mostly useful if you’re calling another API that only accepts
   * elements (like cloneElement does) and you want to avoid an error
   * when your argument is not a React element.
   *
   * Unless you have some very specific reason to add an isValidElement check,
   * you probably don’t need it.
   *
   * @see https://react.dev/reference/react/isValidElement
   */
  declare function isValidElement<P = unknown>(
    object: unknown,
  ): object is ExactReactElement_DEPRECATED<React$ElementType, P>;

  /**
   * `Component` lets you define a React component as a JavaScript class.
   *
   * We recommend defining components as functions instead of classes.
   * [See how to migrate](https://react.dev/reference/react/PureComponent#alternatives).
   *
   * @see https://react.dev/reference/react/Component
   */
  declare class Component<Props, State = void, Snapshot = any> {
    // fields

    props: Props;
    state: State;

    // action methods

    setState(
      partialState: ?Readonly<Partial<State>> | ((prevState: State, props: Props) => ?Readonly<Partial<State>>),
      callback?: () => unknown,
    ): void;

    forceUpdate(callback?: () => void): void;

    // lifecycle methods

    constructor(props: Props, context?: any): void;
    render(): React$Node;
    componentWillMount(): unknown;
    UNSAFE_componentWillMount(): unknown;
    componentDidMount(): unknown;
    componentWillReceiveProps(
      nextProps: Props,
      nextContext: any,
    ): unknown;
    UNSAFE_componentWillReceiveProps(
      nextProps: Props,
      nextContext: any,
    ): unknown;
    shouldComponentUpdate(
      nextProps: Props,
      nextState: State,
      nextContext: any,
    ): boolean;
    componentWillUpdate(
      nextProps: Props,
      nextState: State,
      nextContext: any,
    ): unknown;
    UNSAFE_componentWillUpdate(
      nextProps: Props,
      nextState: State,
      nextContext: any,
    ): unknown;
    getSnapshotBeforeUpdate?(
      prevProps: Props,
      prevState: State,
    ): Snapshot | null;
    componentDidUpdate(
      prevProps: Props,
      prevState: State,
      snapshot: Snapshot,
    ): unknown;
    componentWillUnmount(): unknown;
    componentDidCatch(
      error: Error,
      info: { componentStack: string, ... }
    ): unknown;

    // long tail of other stuff not modeled very well

    refs: any;
    context: any;
    getChildContext(): any;
    static readonly contextType?: Context<any>;
    static displayName?: ?string;
    static childContextTypes: empty;
    static contextTypes: empty;
    static propTypes: any;

    // We don't add a type for `defaultProps` so that its type may be entirely
    // inferred when we diff the type for `defaultProps` with `Props`. Otherwise
    // the user would need to define a type (which would be redundant) to override
    // the type we provide here in the base class.
    //
    // static defaultProps: $Shape<Props>;
  }

  /**
   * `PureComponent` is similar to `Component`, but it skip re-renders with same props.
   *
   * We recommend defining components as functions instead of classes.
   * [See how to migrate](https://react.dev/reference/react/PureComponent#alternatives).
   *
   * @see https://react.dev/reference/react/PureComponent
   */
  declare class PureComponent<Props, State = void, Snapshot = any> extends Component<Props, State, Snapshot> {}

  /**
   * In React 19, `forwardRef` is no longer necessary. Pass `ref` as a prop instead.
   * forwardRef will deprecated in a future release.
   *
   * @see https://react.dev/blog/2024/12/05/react-19#ref-as-a-prop
   * @deprecated
   */
  declare function forwardRef<
    Config extends interface {},
    Instance,
    Renders extends React$Node = React$Node,
  >(
    render: (props: Config, ref: React.RefSetter<Instance>) => Renders,
  ): component(ref?: React.RefSetter<Instance>, ...Config) renders Renders;

  /**
   * `<Fragment>`, often used via `<>...</>` syntax,
   * lets you group elements without a wrapper node.
   *
   * @see https://react.dev/reference/react/Fragment
   */
  declare component Fragment<Renders extends React$Node = undefined>(
    children?: Renders,
    ref?: React.RefSetter<React.FragmentInstance>,
  ) renders Renders;

  /**
   * `Children`lets you manipulate and transform the JSX received as the
   * children prop.
   *
   * Using `Children` is uncommon and can lead to fragile code.
   * [See common alternatives](https://react.dev/reference/react/Children#alternatives).
   *
   * @see https://react.dev/reference/react/Children
   */
  declare const Children: {
    map<T, U, This>(
      children: ChildrenArray<T>,
      fn: (this : This, child: NonNullable<T>, index: number) => U,
      thisArg: This,
    ): Array<NonNullable<U>>,
    forEach<T, This>(
      children: ChildrenArray<T>,
      fn: (this : This, child: T, index: number) => unknown,
      thisArg: This,
    ): void,
    count(children: ChildrenArray<any>): number,
    only<T>(children: ChildrenArray<T>): NonNullable<T>,
    toArray<T>(children: ChildrenArray<T>): Array<NonNullable<T>>,
    ...
  };

  /**
   * `<StrictMode>` lets you find common bugs in your components early
   * during development.
   *
   * @see https://react.dev/reference/react/StrictMode
   */
  declare const StrictMode: (props: { readonly children?: React$Node, ... }) => React$Node;

  /**
   * `<Suspense>` lets you display a fallback until its children have finished
   * loading.
   *
   * @see https://react.dev/reference/react/Suspense
   */
  declare component Suspense<
    TChildren extends React$Node = React$Node,
    TFallback extends React$Node = React$Node,
  >(
    children?: TChildren,
    fallback?: TFallback,
    name?: string,
  ) renders (TChildren | TFallback); // 16.6+

  /**
   * `<Activity>` lets you hide and show parts of the UI.
   */
  declare const Activity: component<Renders extends React.Node = undefined>(
    children: React.Node,
    mode?: 'visible' | 'hidden',
    name?: string,
  ) renders Renders;

  /**
   * `<Profiler>` lets you measure rendering performance of a
   * React tree programmatically.
   *
   * @see https://react.dev/reference/react/Profiler
   */
  declare const Profiler: component(
    children?: React$Node,
    id: string,
    onRender: ProfilerOnRenderCallback,
  );

  /**
   * `use` is a React Hook that lets you read the value of a resource like a
   * `Promise` or `context`.
   *
   * @see https://react.dev/reference/react/use
   */
  declare function use<T>(usable: Usable<T>): T;

  /**
   * `useContext` is a React Hook that lets you read and subscribe to context
   * from your component.
   *
   * @see https://react.dev/reference/react/useContext
   */
  declare hook useContext<T>(context: React.Context<T>): T;

  /**
   * `useState` is a React Hook that lets you add a
   * [state variable](https://react.dev/learn/state-a-components-memory)
   * to your component.
   *
   * @see https://react.dev/reference/react/useState
   */
  declare hook useState<S>(
    initialState: (() => S) | S,
  ): [S, ReactSetStateFunction<S>];

  /**
   * `useReducer` is a React Hook that lets you add a
   * [reducer](https://react.dev/learn/extracting-state-logic-into-a-reducer)
   * to your component.
   *
   * @see https://react.dev/reference/react/useReducer
   */
  declare hook useReducer<S, A extends AnyActionArg>(
    reducer: (state: S, ...args: A) => S,
    initialState: S,
  ): [S, ActionDispatch<A>];

  declare hook useReducer<S, A extends AnyActionArg>(
    reducer: (state: S, ...args: A) => S,
    initialState: S,
    init: undefined,
  ): [S, ActionDispatch<A>];

  declare hook useReducer<S, A>(
    reducer: (state: S, action: A) => S,
    initialState: S,
  ): [S, Dispatch<A>];

  declare hook useReducer<S, A>(
    reducer: (state: S, action: A) => S,
    initialState: S,
    init: undefined,
  ): [S, Dispatch<A>];

  declare hook useReducer<S, I, A extends AnyActionArg>(
    reducer: (state: S, ...args: A) => S,
    initialArg: I,
    init: (initialArg: I) => S,
  ): [S, ActionDispatch<A>];

  declare hook useReducer<S, A, I>(
    reducer: (state: S, action: A) => S,
    initialArg: I,
    init: (initialArg: I) => S,
  ): [S, Dispatch<A>];

  /**
   * `useRef` is a React Hook that lets you reference a value that's
   * not needed for rendering.
   *
   * @see https://react.dev/reference/react/useRef
   */
  declare hook useRef<T>(initialValue: T): RefObject<T>;
  declare hook useRef<T>(initialValue: T | null): RefObject<T | null>;
  declare hook useRef<T>(initialValue: T | undefined): RefObject<T | undefined>;

  /**
   * `useDebugValue` is a React Hook that lets you add a label to a custom Hook
   * in React DevTools.
   *
   * @see https://react.dev/reference/react/useDebugValue
   */
  declare hook useDebugValue<T>(value: T, format?: (value: T) => any): void;

  /**
   * `useEffect` is a React Hook that lets you
   * [synchronize a component with an external system](https://react.dev/learn/synchronizing-with-effects).
   *
   * @see https://react.dev/reference/react/useEffect
   */
  declare hook useEffect(
    create: () => MaybeCleanUpFn,
    deps?: DependencyList,
  ): void;

  /**
   * `useEffectEvent` is a React Hook that lets you
   * [create a stable event function with the latest values that can be called in Effects](https://react.dev/learn/separating-events-from-effects)
   */
  declare hook useEffectEvent<F extends (...args: empty) => unknown>(
    callback: F,
  ): F;

  /**
   * `useLayoutEffect` is a version of useEffect that fires before the browser
   * repaints the screen.
   *
   * `useLayoutEffect` can hurt performance. Prefer `useEffect` when possible.
   *
   * @see https://react.dev/reference/react/useLayoutEffect
   */
  declare hook useLayoutEffect(
    create: () => MaybeCleanUpFn,
    deps?: DependencyList,
  ): void;

  /**
   * `useCallback` is a React Hook that lets you cache a function definition
   * between re-renders.
   *
   * @see https://react.dev/reference/react/useCallback
   */
  declare hook useCallback<T extends (...args: empty) => unknown>(
    callback: T,
    deps: DependencyList,
  ): T;

  /**
   * useMemo is a React Hook that lets you cache the result of a calculation
   * between re-renders.
   *
   * @see https://react.dev/reference/react/useMemo
   */
  declare hook useMemo<T>(
    create: () => T,
    deps: DependencyList,
  ): T;

  /**
   * `useImperativeHandle` is a React Hook that lets you customize the handle
   * exposed as a ref.
   *
   * @see https://react.dev/reference/react/useImperativeHandle
   */
  declare hook useImperativeHandle<T, R extends T = T>(
    ref: React.RefSetter<T> | null | undefined,
    create: () => R,
    deps?: DependencyList,
  ): void;

  /**
   * `useDeferredValue` is a React Hook that lets you defer updating
   * a part of the UI.
   *
   * @see https://react.dev/reference/react/useDeferredValue
   */
  declare hook useDeferredValue<T>(value: T, initialValue?: T): T;

  /**
   * `useTransition` is a React Hook that lets you update the state
   * without blocking the UI.
   *
   * @see https://react.dev/reference/react/useTransition
   */
  declare hook useTransition(): [boolean, TransitionStartFunction];

  /**
   * `startTransition` lets you update the state without blocking the UI.
   *
   * @see https://react.dev/reference/react/startTransition
   */
  declare function startTransition(callback: TransitionFunction): void;

  /**
   * `useId` is a React Hook for generating unique IDs that
   * can be passed to accessibility attributes.
   *
   * @see https://react.dev/reference/react/useId
   */
  declare hook useId(): string;

  /**
   * `useInsertionEffect` allows inserting elements into the DOM
   * before any layout effects fire.
   *
   * `useInsertionEffect` is for CSS-in-JS library authors. Unless you are
   * working on a CSS-in-JS library and need a place to inject the styles,
   * you probably want `useEffect` or `useLayoutEffect` instead.
   *
   * @see https://react.dev/reference/react/useInsertionEffect
   */
  declare hook useInsertionEffect(
    create: () => MaybeCleanUpFn,
    deps?: DependencyList,
  ): void;

  /**
   * `useSyncExternalStore` is a React Hook that lets you subscribe
   * to an external store.
   *
   * @see https://react.dev/reference/react/useSyncExternalStore
   */
  declare hook useSyncExternalStore<Snapshot>(
    subscribe: (onStoreChange: () => void) => () => void,
    getSnapshot: () => Snapshot,
    getServerSnapshot?: () => Snapshot,
  ): Snapshot;

  /**
   * `useOptimistic` is a React Hook that lets you optimistically update
   * the UI.
   *
   * @see https://react.dev/reference/react/useOptimistic
   */
  declare hook useOptimistic<State>(
    passthrough: State,
  ): [State, (action: State | ((pendingState: State) => State)) => void];
  declare hook useOptimistic<State, Action>(
    passthrough: State,
    reducer: (state: State, action: Action) => State,
  ): [State, (action: Action) => void];

  /**
   * `useActionState` is a Hook that allows you to update state based on the
   * result of a form action.
   *
   * @see https://react.dev/reference/react/useActionState
   */
  declare hook useActionState<State>(
    action: (state: Awaited<State>) => State | Promise<State>,
    initialState: Awaited<State>,
    permalink?: string,
  ): [state: Awaited<State>, dispatch: () => void, isPending: boolean];
  declare hook useActionState<State, Payload>(
    action: (state: Awaited<State>, payload: Payload) => State | Promise<State>,
    initialState: Awaited<State>,
    permalink?: string,
  ): [
    state: Awaited<State>,
    dispatch: (payload: Payload) => void,
    isPending: boolean,
  ];

  // Stable ViewTransition and cache APIs from @types/react 19.3.
  declare const ViewTransition: interface {
    (props: ViewTransitionProps): ReactNode;
    readonly $$typeof: symbol;
  };
  declare function addTransitionType(type: string): void;
  declare function cache<CachedFunction extends Function>(fn: CachedFunction): CachedFunction;
  declare function cacheSignal(): null | CacheSignal;

  interface CacheSignal {}

  interface ViewTransitionInstance {
    name: string;
  }

  type ViewTransitionClassPerType = {
    default: string,
    [transitionType: string]: string,
  };
  type ViewTransitionClass = ViewTransitionClassPerType | ViewTransitionClassPerType[string];

  interface ViewTransitionProps {
    children?: ReactNode | undefined;
    default?: ViewTransitionClass | undefined;
    enter?: ViewTransitionClass | undefined;
    exit?: ViewTransitionClass | undefined;
    name?: string | undefined;
    onEnter?: (instance: ViewTransitionInstance, types: Array<string>) => void | (() => void);
    onExit?: (instance: ViewTransitionInstance, types: Array<string>) => void | (() => void);
    onShare?: (instance: ViewTransitionInstance, types: Array<string>) => void | (() => void);
    onUpdate?: (instance: ViewTransitionInstance, types: Array<string>) => void | (() => void);
    ref?:
      | interface {current: ViewTransitionInstance | null}
      | ((instance: ViewTransitionInstance | null) => void | (() => undefined))
      | null
      | undefined;
    share?: ViewTransitionClass | undefined;
    update?: ViewTransitionClass | undefined;
  }
}
