// A dictionary key that is itself a key set stays compact while computing the
// dictionary's keys.

declare const sym: unique symbol;

type DictSource = {
  [key: string]: number,
  [key: symbol]: string,
};

type DictSourceKeys = keyof DictSource;
type Dict = {[key: DictSourceKeys]: boolean};

declare const key: keyof Dict;

key as DictSourceKeys; // OK
key as string | symbol; // OK

type Source = {
  str: number,
  [sym]: string,
};
type SourceKeys = keyof Source;

// Keep the inner key set unresolved while the outer key set is built. This is
// the path where the dictionary-key use must wait without flattening the same
// `KeysT` again.
declare function keysOfKeyedDict<O>(o: O): keyof {
  [key: keyof O]: boolean,
};

declare const source: Source;
const genericKey = keysOfKeyedDict(source);

genericKey as SourceKeys; // OK
genericKey as "str" | typeof sym; // OK

// The same shape across a module boundary stays as `KeysT` while annotation
// inference builds the dictionary and its outer key set.
import type {
  DefinitionKey,
  DictKeyedByKeySet,
} from './deferred_key';

declare const importedKey: keyof DictKeyedByKeySet;

importedKey as DefinitionKey; // OK
importedKey as string | symbol; // OK
