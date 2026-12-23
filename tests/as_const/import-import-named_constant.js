// @flow

import {members, spread} from './import-named_constant';

declare function id<T>(x: T): T;

id(members).kind as 'a'; // OK
id(members).kinds as Readonly<['a']>; // OK
id(spread).kind as 'a'; // OK
id(spread).kind as 'b'; // ERROR
