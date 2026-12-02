// @flow
// .js consumer of a .ts-declared interface whose super was relaxed in .ts.
// Using the imported interface from .js works -- the SuperT check ran at
// the .ts declaration site, not here.

import type {Base, Ext} from "./interface_extends_lib";

interface JsExtFromTs extends Omit<Base, "b"> { // ERROR: builtin Omit is Flow-strict
  c: boolean;
}

declare const x: Ext;
x.a as number; // OK
x.c as boolean; // OK
