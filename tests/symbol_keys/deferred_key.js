// A symbol index signature whose key is written behind a type alias
// application, in a module of its own, so that `keyof DeferredDict` in another
// file is built by signature inference rather than by the checker.

export type Id<T> = T;

export type DeferredDict = {[k: Id<symbol>]: number};

declare export const definitions: {
  [key: string]: number,
  [key: symbol]: string,
};

export type DefinitionKey = keyof typeof definitions;
export type DictKeyedByKeySet = {[key: DefinitionKey]: boolean};
