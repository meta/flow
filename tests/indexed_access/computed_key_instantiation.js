import type {Get} from './computed_key_instantiation_lib';

function f<K extends string>(k: K): Get<{...{foo: number}}, K> { // ERROR here, not in the lib
  return 1 as any;
}
