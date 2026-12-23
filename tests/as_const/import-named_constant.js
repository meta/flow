// @flow

import typeof {action as Action} from './named_constant';

declare function id<T>(x: T): T;

// A generic call doesn't widen the literal types in an annotation.
declare const action: Action;
id(action).kind as 'a'; // OK
id(action).kinds as Readonly<['a', 1]>; // OK
id(action).nested.kind as 'a'; // OK
id(action).kind as 'b'; // ERROR
