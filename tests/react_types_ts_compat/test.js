import * as React from 'react';
import type {DetailedReactHTMLElement} from 'react';
import {} from 'react/compiler-runtime';
import {c} from 'react/compiler-runtime'; // error: no named export c
import JsxRuntime, {Fragment, JSX, jsx} from 'react/jsx-runtime';
import JsxDevRuntime, {jsxDEV, type JSXSource} from 'react/jsx-dev-runtime';

<Fragment />; // ok
<div /> as JSX.Element; // ok
1 as JSX.Element; // error
jsx('div', {}); // error: like createElement, jsx cannot be called
jsxDEV('div', {}); // error
({fileName: 'a.js', lineNumber: 1}) as JSXSource; // ok
JsxRuntime.jsxs as typeof jsx; // ok: the CommonJS module object
JsxDevRuntime.Fragment as typeof Fragment; // ok

declare const fce: React.FunctionComponentElement<{x: number}>;
fce as React.ReactElement<{x: number}>; // ok
fce as React.ReactElement<{x: string}>; // error
declare const node: React.Node;
if (React.isValidElement(node)) {
  node as React.MixedElement; // ok
}

declare const html: React.DetailedReactHTMLElement<{readonly role: string}, HTMLDivElement>;
html as React.ReactElement<{readonly role: string}, string>; // ok
html as React.ReactElement<{readonly role: string}, React.FC<{}>>; // error
html as React.DetailedReactHTMLElement<{readonly role: string}, HTMLElement>; // ok
html as React.DetailedReactHTMLElement<{readonly role?: string}, HTMLDivElement>; // ok
html as DetailedReactHTMLElement<{readonly role: string}, HTMLElement>; // ok
type Bad = React.DetailedReactHTMLElement<{role: number}, HTMLDivElement>; // error

// React.use, React.useDebugValue, Activity
component UseAndDebugTest(numPromise: Promise<number>) {
  React.use(numPromise) as number; // ok
  React.use(numPromise) as string; // error
  React.useDebugValue(123, x => x + 1); // ok
  return null;
}
<React.Activity name="sidebar" mode="hidden"><div /></React.Activity>; // ok
<React.Activity name={123}><div /></React.Activity>; // error
<React.Activity />; // error: missing children
({children: <div />, mode: 'visible', name: 'main'}) as React.ActivityProps; // ok

// Missing @types/react exports & JSX namespace members
declare const divRef: React.ComponentRef<'div'>;
divRef as HTMLDivElement; // ok
divRef as HTMLInputElement; // error
declare const ctx: React.Context<number>;
type CtxVal = React.ContextType<typeof ctx>;
1 as CtxVal; // ok
'a' as CtxVal; // error
declare const red: React.Reducer<number, string>;
type RedState = React.ReducerState<typeof red>;
1 as RedState; // ok
'a' as RedState; // error
({children: <div />}) as React.FragmentProps; // ok
({fallback: null, name: 's'}) as React.SuspenseProps; // ok
({children: (x: number) => x}) as React.ConsumerProps<number>; // ok
'div' as JSX.ElementType; // ok
({key: 'k'}) as JSX.IntrinsicAttributes; // ok
declare const elemClass: globalThis.React.JSX.ElementClass;
elemClass as JSX.ElementClass; // ok: global and module JSX.ElementClass agree
elemClass.render() as React.Node; // ok
type UnconstrainedLMA<C, P> = JSX.LibraryManagedAttributes<C, P>; // ok: unbounded P
type ExoticActivity = React.ExoticComponent<React.ActivityProps>; // ok: object type, no EClassToObject
type ExoticSuspense = React.ExoticComponent<React.SuspenseProps>; // ok
type ProviderExotic = React.ProviderExoticComponent<React.ProviderProps<number>>; // ok
React.forwardRef((props: {a: number}, ref: React.ForwardedRef<HTMLDivElement>) => <div ref={ref} />); // ok
({current: null}) as React.ForwardedRef<HTMLDivElement>; // ok

// CSSProperties interface & nullable Attributes.key
({key: null}) as React.Attributes; // ok
interface CustomCSS extends React.CSSProperties {
  '--brand'?: string;
}
declare const customCss: CustomCSS;
customCss as React.CSSProperties; // ok
declare const cssProps: React.CSSProperties;
cssProps as {[key: string]: any, ...}; // ok: TypeScriptLoose interface flows to object
declare const mr: React.MutableRefObject<HTMLDivElement | null>;
mr as React.RefSetter<HTMLDivElement>; // ok: object type flows to RefSetter
declare const errInfo: React.ErrorInfo;
errInfo as {componentStack?: ?string, ...}; // ok: object type flows to object
