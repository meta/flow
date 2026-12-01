import type {F, G} from './cross_file_extends_def';

// As in TypeScript, the instance of a declare class extends what the
// interfaces merged into it extend.
declare const f: F;
f.x as number; // OK
f.name as string; // OK
f.size() as number; // OK
f.size() as string; // ERROR
f.nope; // ERROR

declare const g: G<boolean>;
g.x as boolean; // OK
g.size() as boolean; // OK
g.size() as number; // ERROR
