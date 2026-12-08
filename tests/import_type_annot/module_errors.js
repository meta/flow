import * as ExportsNS from './exports';

type ImportedModuleApp = import('./exports')<number>; // ERROR: cannot instantiate
interface ExtendsNS extends ExportsNS {} // ERROR: value-as-type
type NSApp = ExportsNS<number>; // ERROR: cannot instantiate
