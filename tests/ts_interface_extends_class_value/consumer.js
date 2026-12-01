// An interface that extends a class value (`typeof C`) inherits the class's
// constructor as a construct signature, and with it its abstractness.

import {BaseValue, ConcreteValue} from './lib';
import type {Base} from './lib';

new ConcreteValue('a').c as string; // OK
new ConcreteValue(1); // ERROR
new BaseValue<number>(); // ERROR: abstract

// The statics of the class and the interface's own members.
BaseValue.make() as number; // OK
BaseValue.extra(); // OK

class Sub extends BaseValue<number> {
  get(): number {
    return 1;
  }
}
new Sub().get() as number; // OK
class Missing extends BaseValue<number> {} // ERROR: `get` is not implemented

declare function instance<T>(c: Class<T>): T;
instance(ConcreteValue).c as string; // OK
instance(ConcreteValue) as Base<number>; // ERROR

declare function got<T>(x: Base<T>): T;
got(new Sub()) as number; // OK
got(new Sub()) as string; // ERROR
