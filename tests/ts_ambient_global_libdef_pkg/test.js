// @flow
import {ambientVal, augmentedVal} from 'pkg-ambient-declare-module';
import type {AmbientType} from 'pkg-ambient-declare-module';
import {ambientVal as rel} from './node_modules/pkg-ambient-declare-module'; // ERROR: no exact declare module for relative path

ambientVal as number; // OK
ambientVal as string; // ERROR: number ~> string
augmentedVal as boolean; // OK
augmentedVal as number; // ERROR: boolean ~> number

declare const at: AmbientType;
at.ok as boolean; // OK
at.ok as number; // ERROR: boolean ~> number
