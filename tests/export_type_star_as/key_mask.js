export type NodeKey = string;
type KeyboardEventModifiers = {key: string, metaKey: boolean};
type Exclude<T, U> = T extends U ? empty : T;
// Annotation inference cannot evaluate the conditional in the keys.
declare export const CONTROL_OR_META: {
  [K in Exclude<keyof KeyboardEventModifiers, 'key'>]?: boolean,
};
