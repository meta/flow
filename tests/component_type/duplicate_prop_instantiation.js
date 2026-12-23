import {withRef} from './duplicate_prop_instantiation_lib';

declare function addRef<P extends {...}>(c: component(...P)): component(ref?: number, ...P);

function f<T>(c: component(x: T)): component(x: T) {
  return withRef(addRef(c)); // ERROR here, not in the lib
}
