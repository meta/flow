/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {
  AbstractIface,
  Ns,
  NewClass,
  PAYLOAD,
  TargetClass,
  TargetIface,
  fnWithIface,
  fnWithNs,
  multiFn,
  newFnWithTypeNs,
  overloaded,
  widget,
} from './target';
import type {Box, BrandNew, LinkedNode, MutualA} from './target';
import {widget as barrelWidget} from './barrel';
import type {Box as BarrelBox} from './barrel';
import {getLibThing, extraLib} from 'libmod';
import {getThing} from 'pkg';
import {getSelf} from './self';
import {Munged} from './munged';
import type {MungedThing} from './munged';

// Valid usages across merged interfaces, generics, overloads, namespaces and classes:
const name: string = widget.name;
const size: number = widget.size;
const id: number = widget.payload.id;
const enabled: boolean = widget.config.enabled;
const tag: string = widget.alias.tag;
const tok: 'tok' = widget.token;
const selfName: string = widget.selfWidget.name;
const selfId: number = widget.selfWidget.payload.id;
const selfAliasName: string = widget.selfViaAlias.name;
const existingB: string = widget.existing.b;
const second: boolean = widget.secondBlock;

declare const box: Box<number>;
const v1: number = box.value;
const v2: number = box.unwrap();
const btag: string = box.tag;
const clonedTag: string = box.clone().tag;
const chainedVal: number = box.chain().value;
interface SubBox<T> extends Box<T> {
  sub: boolean;
}
declare const subBox: SubBox<number>;
const subCloned: boolean = subBox.clone().sub;
const subChained: boolean = subBox.chain().sub;
const subChainedTag: string = subBox.chain().tag;

const r1: string = overloaded(1);
const r2: boolean = overloaded('hi');

const nsExisting: Ns.Existing = {a: 1, b: 'ok'};
const nsAdded: Ns.Added = {flag: true};
const nsBase: number = Ns.baseVal;
const nsExtra: number = Ns.extraVal.id;
declare const nestedTarget: Ns.Inner.NestedTarget;
const nestedFromOuter: number = nestedTarget.fromOuter.a;

const payloadId: number = PAYLOAD.id;
const brandNew: BrandNew = {first: 1, second: 'two'};

declare const linked: LinkedNode;
const linkedVal: number = linked.next.val;
declare const mutA: MutualA;
const mutStr: string = mutA.b.a.aVal;
const shadowedWrapped: number = mutA.b.shadowed.wrapped;

const cls = new TargetClass();
const clsX: number = cls.x;
const clsY: string = cls.y;
declare const clsType: TargetClass;
const clsTypeX: number = clsType.x;
const clsTypeY: string = clsType.y;
const ifaceTag: string = TargetIface.tag;

const newCls = new NewClass();
const newClsA: number = newCls.a;
const newClsB: string = newCls.b;
const multi1: number = multiFn(1);
const multi2: string = multiFn('a');

const inlineDepId: number = widget.inlineDep.id;
const fnNsOld: fnWithNs.Old = 'ok';
const fnNsNew: fnWithNs.New = 1;
const fnIface: fnWithIface = {x: 1};
fnWithIface();
const nestedBarTag: string = Ns.NestedBar.tag;
const selfRefName: string = widget.selfRef.name;
newFnWithTypeNs();
const newFnNsRes: newFnWithTypeNs.Res = 'ok';

// Through a barrel's `export *` and `typeof import`:
const barrelId: number = barrelWidget.payload.id;
const viaBarrelOk: number = widget.viaBarrel;
const viaBarrelParentOk: string | void = widget.barrelParent?.name;
const viaBarrelHelperOk: string | void = widget.barrelHelper?.b;
const viaBarrelNsOk: number = Ns.viaBarrelNs;
const viaAliasOk: boolean = widget.viaAlias;
const viaAliasSelfOk: string | void = widget.aliasSelf?.name;
const viaPlainAliasOk: string = widget.viaPlainAlias;
declare const barrelBox: BarrelBox<string>;
const barrelUnwrapped: string = barrelBox.unwrap();
declare const targetNs: typeof import('./target');
const importedId: number = targetNs.widget.payload.id;

// Library, package, self-augmenting and munged targets:
const libName: string = getLibThing().widget.name;
const libIdCopy: number = getLibThing().idCopy;
const libExtra: number = extraLib().id;
const pkgName: string = getThing().widget.name;
const selfB: string = getSelf().b;
declare const mungedThing: MungedThing;
const mungedName: string = mungedThing.widget.name;
const libCtorId: number = new LibNs.Ctor().libId;

import type {
  AugTargetValOnlyTypeof,
  AugUsesImportedDep,
  AugUsesTargetTypeOnly,
} from './target';
declare const augUsesDep: AugUsesImportedDep;
const augDepId: number = augUsesDep.p.id;
declare const augUsesTarget: AugUsesTargetTypeOnly;
const augTargetNum: number = augUsesTarget.x.fromTarget;
declare const augTargetValTypeof: AugTargetValOnlyTypeof;
const augTargetValNum: number = augTargetValTypeof;

// Negative checks — these MUST error:
const bad1: string = widget.payload.id; // error: number ~> string
const bad2: number = widget.token; // error: 'tok' ~> number
const bad3: string = box.unwrap(); // error: number ~> string
const bad4: number = overloaded('hi'); // error: boolean ~> number
const bad5: Ns.Existing = {a: 1}; // error: missing `b`
const bad6: string = PAYLOAD.id; // error: number ~> string
const bad7: BrandNew = {first: 1}; // error: missing `second`
const bad8: number = widget.selfViaAlias.name; // error: string ~> number
const bad9: string = linked.next.val; // error: number ~> string
const bad10: string = nestedTarget.fromOuter.a; // error: number ~> string
const bad11 = new AbstractIface(); // error: abstract class cannot be instantiated
const bad12: number = box.clone().tag; // error: string ~> number
const bad13: string = subBox.chain().sub; // error: boolean ~> string
const bad14: number = newFnNsRes; // error: string ~> number
const bad15: number = getLibThing().widget.name; // error: string ~> number
const bad16: number = new Munged()._private; // error: munged
const bad17: string = widget.viaBarrel; // error: number ~> string
const bad18: number = widget.viaAlias; // error: boolean ~> number
const bad19: string = augUsesDep.p.id; // error: number ~> string
const bad20: string = augUsesTarget.x.fromTarget; // error: number ~> string
const bad21: string = augTargetValTypeof; // error: number ~> string
