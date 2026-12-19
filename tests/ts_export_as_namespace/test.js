import Thing from './umd_class';
import * as es from './umd_es';

// Type and namespace positions are allowed
declare const i: UmdEs.I;
i.x as number;
i.x as string; // ERROR

declare const mm: UmdCjs.M;
mm.y as string;
mm.y as number; // ERROR

declare const thing: UmdClass;
thing.foo() as number;
thing.foo() as string; // ERROR
declare const sub: UmdClass.SubThing;
sub.z as boolean;
sub.z as string; // ERROR

declare const s: SameFileA.S;
s as SameFileB.S;
s.s as string; // ERROR

// Value positions are not allowed in a module
UmdEs.f(); // ERROR
UmdCjs(); // ERROR
new UmdClass(); // ERROR
type EsNamespace = typeof UmdEs; // ERROR

// The globals and the modules agree
const t: UmdClass = new Thing();
({x: 1}) as es.I as UmdEs.I;

// Existing globals win over UMD globals
Shadowed as number;

// The first file wins between UMD globals
declare const a: Dup.A;
declare const b: Dup.B; // ERROR

// A module with imports declares a global too
declare const y: UmdImports.I; // ERROR: `I` is not an export
// No global for an invalid declaration
declare const sc: Script; // ERROR

// UMD `export = NS; export as namespace NS` merged with global type-only `declare namespace NS`
import UmdMergedMod, {make as mergedMake} from './umd_ns_merge';
import type {Box as MergedBox} from './umd_ns_merge';
declare const box: UmdMerged.Box;
box.a as number;
box.b as string;
box.b as number; // ERROR
declare const gbox: globalThis.UmdMerged.Box;
gbox.a as number;
gbox.b as string;
declare const extra: UmdMerged.Extra;
extra as boolean;
const modBox: MergedBox = mergedMake();
modBox.a as number;
UmdMergedMod.make() as MergedBox;
UmdMerged.make(); // ERROR: UMD global value access

// Value-only CJS UMD global does not leak into globalThis types
declare const badValOnly: globalThis.ValOnlyUmd; // ERROR

// Re-exporting a UMD global as a value reports UMD global value access
export {UmdMerged}; // ERROR
