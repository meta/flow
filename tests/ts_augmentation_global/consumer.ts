/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Valid usages across built-ins, augmented interfaces, generics, overloads, namespaces, globalThis:
const title: string = myWindow.title;
const id: number = myWindow.payload.id;
const enabled: boolean = myWindow.config.enabled;
const tag: string = myWindow.alias.tag;
const tok: 'tok' = myWindow.token;
const selfTitle: string = myWindow.selfWin.title;
const selfId: number = myWindow.selfWin.payload.id;
const selfAliasTitle: string = myWindow.selfViaAlias.title;

declare const box: MyBox<number>;
const v1: number = box.value;
const v2: number = box.unwrap();
const btag: string = box.tag;
const clonedTag: string = box.clone().tag;
const chainedVal: number = box.chain().value;
interface SubBox<T> extends MyBox<T> {
  sub: boolean;
}
declare const subBox: SubBox<number>;
const subCloned: boolean = subBox.clone().sub;
const subChained: boolean = subBox.chain().sub;
const subChainedTag: string = subBox.chain().tag;

const r1: string = overloaded(1);
const r2: boolean = overloaded('hi');

const nsExisting: GlobalNs.Existing = {a: 1, b: 'ok'};
const nsAdded: GlobalNs.Added = {flag: true};
const nsBase: number = GlobalNs.baseVal;
const nsExtra: number = GlobalNs.extraVal.id;
declare const nestedTarget: GlobalNs.Inner.NestedTarget;
const nestedFromOuter: number = nestedTarget.fromOuter.a;

const gPayload: number = MY_GLOBAL_PAYLOAD.id;
const gtPayload: number = globalThis.MY_GLOBAL_PAYLOAD.id;
const gtBrandNew: globalThis.BrandNewGlobal = {first: 1, second: 'two'};
const gtMulti1: number = globalThis.multiGlobalFn(1);
const gtMulti2: string = globalThis.multiGlobalFn('a');

const brandNew: BrandNewGlobal = {first: 1, second: 'two'};
const arrFirst: number = [1, 2, 3].customFirst();

declare const linked: LinkedNode;
const linkedVal: number = linked.next.val;
declare const mutA: MutualA;
const mutStr: string = mutA.b.a.aVal;

const libCls = new LibGlobalClass();
const libClsX: number = libCls.x;
const libClsY: string = libCls.y;
declare const libClsType: LibGlobalClass;
const libClsTypeX: number = libClsType.x;
const libClsTypeY: string = libClsType.y;
const libIfaceTag: string = LibGlobalIface.tag;

const newCls = new NewGlobalClass();
const newClsA: number = newCls.a;
const newClsB: string = newCls.b;

const inlineDepId: number = myWindow.inlineDep.id;
const fnNsOld: globalFnWithNs.Old = 'ok';
const fnNsNew: globalFnWithNs.New = 1;
const fnIface: globalFnWithIface = {x: 1};
globalFnWithIface();
const nestedBarTag: string = GlobalNs.NestedBar.tag;
const selfRefTitle: string = myWindow.selfRef.title;
newFnWithTypeNs();
const newFnNsRes: newFnWithTypeNs.Res = 'ok';

declare const umdImported: UmdWithImports.UmdImported;
const umdId: number = umdImported.payload.id;
const umdShadowTag: 'shadowed-array' = umdImported.shadowed.tag;
declare const umdObj: UmdWithImports.Object;
const umdObjProp: number = umdObj.customProp;
const umdObjAsObj: Object = umdObj;
declare const umdExtra: UmdWithImports.ExtraConfig;
const umdEnabled: boolean = umdExtra.enabled;

const logOk: boolean = console.customLog('hi');
const domLogOk: number = console.domLog();
const consoleInstOk: boolean = new console.Console().customLog('hi');
const usesDep: UsesImportedTypeWithSameNameVar = {payload: {id: 1, tag: 'ok'}};
const depVarNum: number = DepPayload;
const localValTok: 'val-tok' = localValOnlyCopy;
const localValIface: localValOnly = {tag: 'hi'};
const selfMergedOk: boolean = SelfMergedVarNs.ok;
declare const usesGlobalFnNs: UsesGlobalFnNs;
const globalFnNsOld: string = usesGlobalFnNs.r;
declare const globalFnTypeof: GlobalFnWithIfaceTypeof;
globalFnTypeof();

// Negative checks — these MUST error:
const bad1: string = myWindow.payload.id; // error: number ~> string
const bad2: number = myWindow.token; // error: 'tok' ~> number
const bad3: string = box.unwrap(); // error: number ~> string
const bad4: number = overloaded('hi'); // error: boolean ~> number
const bad5: GlobalNs.Existing = {a: 1}; // error: missing `b`
const bad6: string = globalThis.MY_GLOBAL_PAYLOAD.id; // error: number ~> string
const bad7: BrandNewGlobal = {first: 1}; // error: missing `second`
const bad8: string = [1, 2, 3].customFirst(); // error: number ~> string
const bad9: number = myWindow.selfViaAlias.title; // error: string ~> number
const bad10: string = linked.next.val; // error: number ~> string
const bad11: string = nestedTarget.fromOuter.a; // error: number ~> string
const bad12 = new LibAbstractIface(); // error: abstract class cannot be instantiated
const bad13: number = box.clone().tag; // error: string ~> number
const bad14: string = subBox.chain().sub; // error: boolean ~> string
const bad15: number = newFnNsRes; // error: string ~> number
const bad16: string = umdImported.payload.id; // error: number ~> string
const bad17: number = umdExtra.enabled; // error: boolean ~> number
const bad18: number = umdImported.shadowed.tag; // error: 'shadowed-array' ~> number
const bad19: number = console.customLog('hi'); // error: boolean ~> number
const bad20: string = console.domLog(); // error: number ~> string
const bad21: string = DepPayload; // error: number ~> string
const bad22: number = localValOnlyCopy; // error: 'val-tok' ~> number
const bad23: string = SelfMergedVarNs.ok; // error: boolean ~> string
const bad24: number = usesGlobalFnNs.r; // error: string ~> number
const bad25: string = globalFnTypeof; // error: () => void ~> string
