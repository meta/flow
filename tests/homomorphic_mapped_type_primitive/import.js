import {readonlyUnionLength} from './export';

// The export's type is inferred from its annotation through `Readonly<'a' | 'b'>`.
readonlyUnionLength as number; // OK
readonlyUnionLength as string; // ERROR
