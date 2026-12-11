// @flow

// In a tuple type written in Flow, only the last spread can have an unknown number of elements.
import type { Lead } from './non_last_rest';

type Concat<A extends ReadonlyArray<unknown>, B extends ReadonlyArray<unknown>> = [...A, ...B]; // ERROR
declare const arrays: Concat<Array<string>, ReadonlyArray<number>>;
arrays as empty; // OK: the tuple type is `any`

type LeadingFlow = [...Array<string>, boolean]; // ERROR
declare const leadingFlow: LeadingFlow;
leadingFlow as empty; // OK: the tuple type is `any`

type MiddleFlow = [number, ...Array<string>, boolean]; // ERROR
declare const middleFlow: MiddleFlow;
middleFlow as empty; // OK: the tuple type is `any`

// Spreading imported TS leading-rest tuples in Flow collapses multiple rests cleanly
// and reports errors anchored in the current file.
type DoubleLead = [...Lead, ...Lead];
const dlOk: DoubleLead = ['a', 1, 'b', 2]; // OK
const dlBad: DoubleLead = [true]; // ERROR
type SpreadAfterInexact = [...[boolean, ...], ...Lead]; // ERROR
