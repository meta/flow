// @flow

import * as React from "react";

type PropsA = Readonly<{ foo: number, bar?: string, ... }>;
type PropsB = Readonly<{ foo: boolean, baz?: string, ... }>;
type PropsC = Readonly<{ foo?: string, baz?: string, ... }>;

type PropsPoly<P> = Readonly<{ foo: P, bar?: P, ... }>;

type PropsOmit = Readonly<Omit<PropsA, 'bar'>>;
type PropsMapped = Readonly<{[key in keyof PropsA]: () => PropsA[key]}>;

type PropsSpread = Readonly<{...PropsA, ...PropsC, ...}>;

function test1(Foo: React.ComponentType<PropsA>) {;
    return <Foo foo={/* here */} />;
}

function test2(Foo: component (foo: number, bar?: string)) {
    return <Foo foo={/* here */} />;
}

function test3(Foo: component(...props: {...PropsA, ...})) {
    return <Foo foo={/* here */} />;
}

function test4() {
    declare class Foo extends React.Component<PropsA> {}
    return <Foo foo={/* here */} />;
}

function test5(Foo: React.ComponentType<PropsA>) {
    return <Foo foo={/* here */} />;
}

function test6<P>(Foo: React.ComponentType<PropsPoly<P>>): any {
    return <Foo foo={/* here */} />;
}

function test7<P>(Foo: React.ComponentType<{...PropsA, ...PropsPoly<P>, ...}>): any {
    return <Foo foo={/* here */} />;
}

function test8<P extends React.ComponentType<PropsA>>(Foo: P): any {
    return <Foo foo={/* here */} />;
}

function test9<P extends PropsA>(Foo: React.ComponentType<P>): any {
    return <Foo foo={/* here */} />;
}

function testUnion1(Foo: React.ComponentType<PropsA | PropsA>): any {
    return <Foo foo={/* here */} />;
}

function testUnion2(Foo: React.ComponentType<PropsA | PropsB>): any {
    return <Foo foo={/* here */} />;
}

function testUnion3(Foo: React.ComponentType<PropsA | PropsC>): any {
    return <Foo foo={/* here */} />;
}

function testIntersection1(Foo: React.ComponentType<PropsA & PropsB>): any {
    return <Foo foo={/* here */} />;
}

function testIntersection2(Foo: React.ComponentType<PropsA & (PropsB & PropsC)>): any {
    return <Foo foo={/* here */} />;
}

function testIntersection3(Foo: React.ComponentType<PropsA | (PropsB & PropsC)>): any {
    return <Foo foo={/* here */} />;
}

function testIntersection4(Foo: React.ComponentType<PropsA & (PropsB | PropsC)>): any {
    return <Foo foo={/* here */} />;
}

function testOmit(Foo: React.ComponentType<PropsOmit>) {;
    return <Foo foo={/* here */} />;
}

function testMapped(Foo: React.ComponentType<PropsMapped>) {;
    return <Foo foo={/* here */} />;
}

function testSpread(Foo: React.ComponentType<PropsSpread>) {;
    return <Foo foo={/* here */} />;
}

function testGeneric() {
    declare function Foo<T>(props: {value: T, onChange: (x: T) => void}): React.Node;
    return <Foo value={42} onChange={/* here */} />;
}

function testDefaultProps() {
    declare class Foo extends React.Component<{foo: number, bar: string}> {
        static defaultProps: {bar: string};
    }
    return <Foo foo={42} bar={/* here */} />;
}
