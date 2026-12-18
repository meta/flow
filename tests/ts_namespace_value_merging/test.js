import path from 'path-like';

path.parse('') as {root: string};
path.posix.parse('') as {root: string};
path.sep as string;

path.sep as number; // ERROR
path.posix.parse('') as number; // ERROR

import CyclicExportEquals from './cyclic_self_export_equals';
import {X as CyclicEsm} from './cyclic_self_esm';
import CyclicCjsMid from './cyclic_self_cjs_mid';
import {U as CyclicUnion} from './cyclic_self_union';

CyclicExportEquals;
CyclicEsm;
CyclicCjsMid;
CyclicUnion;
