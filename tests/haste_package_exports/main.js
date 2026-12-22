import root from 'my-haste-pkg';
import pkgJson from 'my-haste-pkg/package.json';
import {privateVal} from 'my-haste-pkg/private/foo';
import {untargetedVal} from 'my-haste-pkg/untargeted-null';
import {fallbackVal} from 'my-haste-pkg/no-match';
import {blockedVal} from 'my-haste-pkg/blocked/deep'; // ERROR: blocked by `flow: null`
import {secretVal} from 'my-haste-pkg/src/secret'; // ERROR: not exported (and must not fall back to node_modules)
import emptyPkg from 'empty-exports-pkg'; // ERROR: `"exports": {}` blocks root `.`
import {fromMain as relPkg} from './empty_pkg'; // OK: relative import ignores `package.json#exports`

root as number;
root as string; // ERROR
pkgJson.name as string;
privateVal as 'private';
privateVal as number; // ERROR
untargetedVal as 'untargeted';
untargetedVal as number; // ERROR
fallbackVal as 'fallback';
fallbackVal as number; // ERROR
relPkg as 'from-main';
relPkg as number; // ERROR
blockedVal;
secretVal;
emptyPkg;
