// @flow

import {action, kind} from './named_constant';
import typeof {action as Action} from './named_constant';
import * as constants from './named_constant';

declare function id<T>(x: T): T;

id(action).kind as 'a'; // OK
id(action).kinds as Readonly<['a', 1]>; // OK
id(action).nested.kind as 'a'; // OK
id(action).kind as 'b'; // ERROR

id({kind} as const).kind as 'a'; // OK

declare const typed: Action;
id(typed).kind as 'a'; // OK

export const members = {kind: constants.kind, kinds: [constants.kind]} as const;
export const spread = {...constants} as const;
id(members).kind as 'a'; // OK
id(members).kinds as Readonly<['a']>; // OK
id(spread).kind as 'a'; // OK
