// @flow

type ReadonlyDict = {readonly [key: string]: string, ...} & {readonly [key: string]: string, ...};
declare const dict: ReadonlyDict;
dict.key = 'changed'; // ERROR

type ReadonlyPropWithDict = {readonly key: string, ...} & {readonly [key: string]: string, ...};
declare const propWithDict: ReadonlyPropWithDict;
propWithDict.key = 'changed'; // ERROR

interface SetterInterface {
  set value(value: string): void;
}
type WithSetter = SetterInterface & {other: number, ...};
declare const setter: WithSetter;
setter.value = 'ok';
function readSetter(v: WithSetter): string {
  return v.value; // ERROR
}

interface GetterSetterInterface {
  get value(): string;
  set value(value: string | number): void;
}
type WithGetterSetter = GetterSetterInterface & {other: number, ...};
declare const getterSetter: WithGetterSetter;
getterSetter.value = 42;
function readGetterSetter(v: WithGetterSetter): string {
  return v.value;
}

interface ConstructableBase {
  new (): {x: number, ...};
}
interface DerivedConstructable extends ConstructableBase {
  x: number;
}
type WithConstructable = DerivedConstructable & {y: number, ...};
declare const constructable: WithConstructable;
new constructable();

interface A {a: string;}
interface B {b: number;}
interface C {c: boolean;}
interface D {d: string;}
type AB = A & B;
type CD = C & D;
type ABCD = AB & CD;
declare const abcd: ABCD;
abcd.a as string;
abcd.b as number;
abcd.c as boolean;
abcd.d as string;

type WriteonlyProp = {writeonly value: string, ...} & {other: number, ...};
declare const writeonlyProp: WriteonlyProp;
writeonlyProp.value = 'ok';
writeonlyProp.value = 42; // ERROR
function readWriteonlyProp(v: WriteonlyProp): string {
  return v.value; // ERROR
}

type WriteonlyDict = {writeonly [key: string]: string, ...} & {other: number, ...};
declare const writeonlyDict: WriteonlyDict;
writeonlyDict.value = 'ok';
writeonlyDict.value = 42; // ERROR
function readWriteonlyDict(v: WriteonlyDict): string {
  return v.value; // ERROR
}

import type {ImportedReadonlyDictionary} from './typescript';
declare const importedReadonlyDictionary: ImportedReadonlyDictionary;
importedReadonlyDictionary.key = 'changed'; // ERROR

type NumericDictionary = {[key: number]: string, ...} & {extra: number, ...};
declare const numericDictionary: NumericDictionary;
numericDictionary.extra = 42;
function readNumericDictionary(v: NumericDictionary): empty {
  return v.extra; // ERROR
}

import type {ImportedTypeScriptMember} from './typescript';
type ExactAndTypeScript = {shared: string} & ImportedTypeScriptMember;
declare const inexactShared: {shared: string, other: number, ...};
inexactShared as ExactAndTypeScript; // ERROR

interface Enableable {
  enable(): void;
}
declare const MergedCtor: Class<Enableable & interface {constructor(x: number): void}>;
new MergedCtor(1);

import {
  selfKeyedProp,
  mutualKeyedProp,
  nestedSelfKeyedProp,
  growingExport,
} from './cyclic_keys';
selfKeyedProp as string; // ERROR
mutualKeyedProp as string; // ERROR
nestedSelfKeyedProp as string; // ERROR
growingExport as string;

type Merge<A, B> = A & B;
type M1 = Merge<{a: number, ...}, {b: string, ...}>;
type M2 = Merge<M1, {c: boolean, ...}>;
type M3 = Merge<M2, {d: number, ...}>;
type M4 = Merge<M3, {e: string, ...}>;
declare const m5: M4 & {f: boolean, ...};
m5.a as number;
m5.f as boolean;
m5.a as string; // ERROR

type Getter<T> = {get: () => T, expect(): void, ...};
type ClickableGetter<T> = Getter<T> & {click(): void, ...};
declare opaque type OpaqueClickableGetter<T>: Getter<T> & {click(): void, ...};
interface Clickable {click(): void}
interface Expectable {expect(): void}
declare const clickableGetter: ClickableGetter<number>;
clickableGetter as Clickable & Expectable;
declare const opaqueClickableGetter: OpaqueClickableGetter<number>;
opaqueClickableGetter as Clickable & Expectable;

type Project = Readonly<{project?: Readonly<{x?: ?number, y?: string, ...}>, ...}>;
type NumberProject = Readonly<{project?: {x?: number, ...}, ...}>;
declare function takeProjects<T>(box: {v: Array<Project & T>}): void;
declare const projects: {v: Array<Project & NumberProject>};
takeProjects<NumberProject>(projects);
declare function takeProjectRows<T>(
  rows: ReadonlyArray<Project & T>,
  cb: (rows: ReadonlyArray<Project & T>) => void,
): void;
declare const projectRows: ReadonlyArray<Project & NumberProject>;
declare const onProjectRows: (rows: ReadonlyArray<Project & NumberProject>) => void;
takeProjectRows<NumberProject>(projectRows, onProjectRows);

type LoadState = 'loading' | 'loaded';
type WithLoadState<out T> = T & interface {readonly loadState: LoadState};
declare function takeLoadState<
  T extends interface {readonly loadState?: ?LoadState} & {error: ?string, ...},
>(x: T): void;
declare const withLoadState: WithLoadState<{error: ?string, ...}>;
takeLoadState(withLoadState);

type WithB<T> = T & {b: string, ...};
declare const exactWithB: WithB<{a: number}>;
exactWithB.a as number;

declare opaque type DefaultGetter<T = any>: Getter<T> & {click(): void};
declare function takeDefaultGetter(x: DefaultGetter<>): void;
function passDefaultGetter<T>(x: DefaultGetter<T>) {
  takeDefaultGetter(x);
}
