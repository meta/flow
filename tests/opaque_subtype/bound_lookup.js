import type {ObjBound} from './bound_lookup_export';

declare const x: ObjBound;
x.b; // Error: `b` is missing in the bound

interface HasA {a: number}
declare opaque type WithA: HasA;
interface ExtendsWithA extends WithA { a: string } // Error: `string` is incompatible with `number` in the bound
