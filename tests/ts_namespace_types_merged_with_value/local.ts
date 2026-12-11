/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Local var/let/const + type-only namespace merging in both orders
declare namespace nsFirst {
    export interface T {
        x: number;
    }
}
const nsFirst: nsFirst.T = { x: 1 };
const okNsFirst: nsFirst.T = nsFirst;
const okNsFirstVal: number = nsFirst.x;
const badNsFirstVal: string = nsFirst.x; // ERROR: number ~> string
const badNsFirstBare: nsFirst = nsFirst; // ERROR: value-as-type

let varFirst: varFirst.T = { y: 'hi' };
declare namespace varFirst {
    export interface T {
        y: string;
    }
}
const okVarFirst: varFirst.T = varFirst;
const badVarFirstVal: number = varFirst.y; // ERROR: string ~> number
const badVarFirstBare: varFirst = varFirst; // ERROR: value-as-type

// Arrow function const + type-only namespace (unannotated and self-referential annotated)
const arrowFn = (n: number): number => n;
declare namespace arrowFn {
    export interface Out {
        v: number;
    }
}
const okArrow: arrowFn.Out = { v: arrowFn(1) };
const badArrow: string = arrowFn(1); // ERROR: number ~> string

const arrowFnSelf: (n: number) => arrowFnSelf.Out = (n) => ({ v: n });
declare namespace arrowFnSelf {
    export interface Out {
        v: number;
    }
}
const okArrowSelf: arrowFnSelf.Out = arrowFnSelf(1);
const badArrowSelf: string = arrowFnSelf(1).v; // ERROR: number ~> string

// Multiple reopened type-only namespaces merged with const
declare namespace multi {
    export interface A {
        a: number;
    }
}
const multi: multi.A = { a: 1 };
declare namespace multi {
    export interface B {
        b: string;
    }
}
const okMultiA: multi.A = multi;
const okMultiB: multi.B = { b: 'ok' };
const badMultiB: multi.B = { b: 1 }; // ERROR: number ~> string

// Value-bearing namespace + var/const must still error in both orders
declare namespace valNsBefore {
    export const k: number;
}
declare var valNsBefore: { x: number }; // ERROR: name-already-bound

declare var valNsAfter: { x: number };
declare namespace valNsAfter { // ERROR: name-already-bound
    export const k: number;
}

// Self-referential value cycle still errors
declare namespace badCycle {
    export interface T {
        x: number;
    }
}
declare var badCycle: typeof badCycle; // ERROR: recursive-definition

// Hoisted `var` inside a control-flow block still merges with sibling type-only namespace
declare namespace hoistedVar {
    export interface T {
        a: number;
    }
}
declare const cond: boolean;
if (cond) {
    var hoistedVar: hoistedVar.T = { a: 1 };
}
const okHoisted: hoistedVar.T = { a: 2 };
const badHoisted: hoistedVar.T = { a: 'no' }; // ERROR: string ~> number

// Object literal with `this` + type-only namespace
const objWithThis = {
    a: 1,
    m: function (this: { a: number }): number {
        return this.a;
    },
};
declare namespace objWithThis {
    export type T = number;
}
const okObjThis: objWithThis.T = objWithThis.m();
const badObjThis: string = objWithThis.m(); // ERROR: number ~> string

// `import type * as` must not be hijacked by a same-named `const`
import type * as ImportedNs from './cjs_var';
const ImportedNs: ImportedNs.Opts = { n: 1 };
const okImportedNs: ImportedNs.Opts = ImportedNs;
const badImportedNs: string = okImportedNs.n; // ERROR: number ~> string

// Redeclared `var` + type-only namespace must not disagree between resolver and name_def
var redeclUninitThenInit;
var redeclUninitThenInit: number = 1; // ERROR: var redeclaration
declare namespace redeclUninitThenInit {
    export interface T {
        a: number;
    }
}
const okRedecl1: redeclUninitThenInit.T = { a: 1 };
const badRedecl1: redeclUninitThenInit.T = { a: 'no' }; // ERROR: string ~> number

var redeclUninitOnly; // ERROR: invalid-declaration
var redeclUninitOnly; // ERROR: var redeclaration + invalid-declaration
declare namespace redeclUninitOnly {
    export type T = string;
}
const okRedecl2: redeclUninitOnly.T = 'ok';
const badRedecl2: redeclUninitOnly.T = 1; // ERROR: number ~> string

var redeclTwoInits: number = 1;
var redeclTwoInits = 2; // ERROR: var redeclaration
declare namespace redeclTwoInits {
    export type T = string;
}
const okRedecl3: redeclTwoInits.T = 'ok';
const badRedecl3: redeclTwoInits.T = 1; // ERROR: number ~> string

declare var declThenVar: number;
var declThenVar = 1; // ERROR: var redeclaration
declare namespace declThenVar {
    export type T = string;
}
const okRedecl4: declThenVar.T = 'ok';
const badRedecl4: declThenVar.T = 1; // ERROR: number ~> string

// Namespace before interface + const must not crash with MissingEnvWrite
declare namespace nsIfaceConst {
    export type T = string;
}
interface nsIfaceConst { // ERROR: name-already-bound
    a: number;
}
const nsIfaceConst: nsIfaceConst.T = 'ok';
const badNsIfaceConst: nsIfaceConst.T = 1; // ERROR: number ~> string

export {
    okNsFirst,
    okNsFirstVal,
    badNsFirstVal,
    badNsFirstBare,
    okVarFirst,
    badVarFirstVal,
    badVarFirstBare,
    okArrow,
    badArrow,
    okArrowSelf,
    badArrowSelf,
    okMultiA,
    okMultiB,
    badMultiB,
    okHoisted,
    badHoisted,
    okObjThis,
    badObjThis,
    okImportedNs,
    badImportedNs,
    okRedecl1,
    badRedecl1,
    okRedecl2,
    badRedecl2,
    okRedecl3,
    badRedecl3,
    okRedecl4,
    badRedecl4,
    nsIfaceConst,
    badNsIfaceConst,
};
