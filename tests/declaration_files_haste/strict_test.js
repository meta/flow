/* @flow strict */

// DtsShadowed.d.ts is an included TypeScript declaration file, so it counts as strict.
import {fun as dtsFun} from 'DtsShadowed';
// An explicit `@flow` pragma in an included TypeScript declaration file still makes it non-strict.
import {fun as dtsFlowPragmaFun} from 'DtsFlowPragma'; // error: nonstrict-import
// NotIncluded.d.ts is outside the includes, so the module is the non-strict NotIncluded.js.
import {fun as notIncludedFun} from 'NotIncluded'; // error: nonstrict-import

dtsFun();
dtsFlowPragmaFun();
notIncludedFun();
