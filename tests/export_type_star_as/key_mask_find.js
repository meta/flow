// `./key_mask_types` re-exports `./key_mask` with `export type *`, which must not evaluate the
// value `CONTROL_OR_META`. Its exports are first needed inside the hint of the callback.
import type {Node} from './key_mask_node';

declare function find<T>(xs: Array<T>, f: (x: T) => boolean): T | void;

declare const nodes: Array<Node>;
find(nodes, node => node.key === 'a'); // OK

// `import type` of the value through `./key_mask_types` does not evaluate it either.
import type {Shortcut} from './key_mask_shortcut';

declare const shortcuts: Array<Shortcut>;
find(shortcuts, shortcut => shortcut.mods != null); // OK
