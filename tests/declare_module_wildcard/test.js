// Basic suffix wildcard on missing relative, bare, and zero-length match
import missingCss, {cssKind as missingKind, type CssMap} from './missing.css';
import pkgCss from 'pkg/theme.css';
import emptyPrefixCss from '.css';

missingCss['btn'] as string;
missingCss['btn'] as number; // ERROR
missingKind as 'css';
missingKind as 'module-css'; // ERROR
pkgCss['nav'] as string;
emptyPrefixCss['root'] as string;
declare const cssMapVal: CssMap;
cssMapVal['x'] as string;
cssMapVal['x'] as number; // ERROR

// Existing ResourceFile on disk uses matching wildcard declare module
import realCss, {cssKind as realKind} from './real.css';
import svgUrl, {SvgIcon} from './logo.svg';
import pngUrl from './unmatched.png';

realCss['a'] as string;
realCss['a'] as number; // ERROR (not untyped any!)
realKind as 'css';
realKind as number; // ERROR
svgUrl as 'svg-url';
svgUrl as number; // ERROR
SvgIcon() as string;
SvgIcon() as number; // ERROR
pngUrl as string;
pngUrl as number; // ERROR (fallback to default resource file string type)

// Existing typed source file beats wildcard declare module
import {fromRealFile} from './real.svg';
fromRealFile as 'real-file';
fromRealFile as number; // ERROR

// Specificity: exact > longest prefix > longest suffix
import exactCss from 'exact.css';
import modCss, {cssKind as modKind} from './app.module.css';
import fooAny from 'foo/anything';
import fooEmpty from 'foo/';
import fooCss from 'foo/a.css';
import fooBarCss from 'foo/bar/a.css';
import fooModCss from 'foo/a.module.css';
import rawTxt from './note.txt?raw';
import rawSvg from './icon.svg?raw';

exactCss as 'exact';
exactCss as 'css'; // ERROR
modCss['x'] as 'module-css';
modCss['x'] as number; // ERROR
modKind as 'module-css';
modKind as 'css'; // ERROR
fooAny as 'foo';
fooAny as number; // ERROR
fooEmpty as 'foo';
fooCss as 'foo-css';
fooCss as 'foo'; // ERROR
fooBarCss as 'foo-bar';
fooBarCss as 'foo-css'; // ERROR
fooModCss as 'foo-css';
fooModCss as 'module-css'; // ERROR
rawTxt as 'raw';
rawTxt as 'svg-raw'; // ERROR
rawSvg as 'svg-raw';
rawSvg as 'raw'; // ERROR

// Overlap guard: 'a*a' matches 'aa' and 'aba', not 'a'
import aa from 'aa';
import aba from 'aba';
import singleA from 'a'; // ERROR: cannot-resolve-module
aa as 'aa';
aba as 'aa';

// Non-matching and invalid multi-wildcard
import noDotCss from 'css'; // ERROR: cannot-resolve-module
import multiStar from 'axbyc'; // ERROR: cannot-resolve-module
import multiStarLiteral from 'a*b*c'; // ERROR: cannot-resolve-module

// Existing ResourceFile mapped via module.name_mapper matches wildcard declare module
import mappedRealCss from '@styles/real';
mappedRealCss['a'] as string;
mappedRealCss['a'] as number; // ERROR

// Cyclic / self-matching wildcards do not panic
import * as selfStar from 'self-star/bar';
import * as selfExports from 'self-exports/bar';
import * as cycleA from 'cycle-a/bar';
import * as selfTs from 'self-ts/bar';
selfStar;
selfExports;
cycleA;
selfTs;

// Discovered .d.ts global libdef (not listed in [libs])
import textContent from './notes.txt';
import shorthandVal from './foo.shorthand';
textContent as string;
textContent as number; // ERROR
shorthandVal as {};
shorthandVal as number; // ERROR

// Wildcard declare module inside libdef (import & export *)
import {fromLib, tag as fromLibTag, type FromLibMap} from 'consumer-in-lib';
fromLib['k'] as string;
fromLib['k'] as number; // ERROR
fromLibTag as 'foo';
fromLibTag as number; // ERROR
declare const libMap: FromLibMap;
libMap['k'] as string;
libMap['k'] as number; // ERROR

// Merged wildcard declare module blocks
import {first, second} from './x.merged';
first as string;
first as number; // ERROR
second as number;
second as string; // ERROR

// Re-export from a wildcard module through a source file
import {cssKind as reexportedKind} from './reexport';
reexportedKind as 'css';
reexportedKind as number; // ERROR

// require, dynamic import, $Exports, import typeof
const reqCss = require('./req.css');
reqCss.cssKind as 'css';
reqCss.cssKind as number; // ERROR

const dynCss = import('./dyn.css');
dynCss as Promise<{readonly default: CssMap, readonly cssKind: 'css'}>;
dynCss as Promise<number>; // ERROR

declare const exportsCss: $Exports<'./expr.css'>;
exportsCss.cssKind as 'css';
exportsCss.cssKind as number; // ERROR

import typeof {cssKind as typeofKind} from './typeof.css';
declare const tk: typeofKind;
tk as 'css';
tk as number; // ERROR

import type {ImportedCssMap, ImportedDefault} from './import_type';
declare const icm: ImportedCssMap;
icm['k'] as string;
icm['k'] as number; // ERROR
declare const idf: ImportedDefault;
idf['k'] as string;
idf['k'] as number; // ERROR

// declare module continues to only be supported in global libdefs
declare module '*.in-source' { // ERROR: NonLibdefToplevelDeclareModule
  declare export default number;
}
import fromSourceDecl from './x.in-source'; // ERROR: cannot-resolve-module
import fromModuleDts from './x.in-module-dts'; // ERROR: cannot-resolve-module
