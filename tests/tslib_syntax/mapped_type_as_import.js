import type {ExportedGrouped} from './mapped_type_as';

declare const g: ExportedGrouped<{type: 'Identifier', name: string}>;
g.Identifier.whole as {type: 'Identifier', name: string}; // OK
g.Identifier.whole as {type: 'Literal', value: number}; // ERROR
