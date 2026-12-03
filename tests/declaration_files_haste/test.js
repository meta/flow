/* @flow */

var Implicit = require('ImplicitProvidesModule');
Implicit.fun() as string;

// Flow.js and Flow.js.flow are both @flow
var Flow = require('Flow');
Flow.x as empty; // error: should be number

// FlowShadowed.js is @flow, but FlowShadowed.js.flow is not, so it actually is NOT @flow.
var FlowShadowed = require('FlowShadowed');
FlowShadowed as empty; // no error, whole module is `any`

// Neither NotFlow.js nor NotFlow.js.flow are @flow, so this is `any`
var NotFlow = require('NotFlow');
NotFlow as empty; // no error, whole module is `any`

// NotFlowShadowed.js is not @flow, but NotFlowShadowed.js.flow is, so it actually is @flow.
var NotFlowShadowed = require('NotFlowShadowed');
NotFlowShadowed.x as empty; // error: should be number

// DtsShadowed.js is not @flow, but its sibling DtsShadowed.d.ts provides the module.
import {fun as dtsFun} from 'DtsShadowed';
import type {T as DtsT} from 'DtsShadowed';
dtsFun() as empty; // error: should be number
'' as DtsT; // error: should be number

// DtsAndFlowShadowed.js.flow and DtsAndFlowShadowed.d.ts are duplicate providers; the .d.ts is used.
import {fun as dtsAndFlowFun} from 'DtsAndFlowShadowed';
dtsAndFlowFun() as empty; // error: should be number

// NotIncluded.d.ts is outside typescript_library_definition_support.includes, so NotIncluded.js provides the module.
import {fun as notIncludedFun} from 'NotIncluded';
notIncludedFun() as empty; // error: should be string
