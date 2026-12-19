// @flow

import type {User, Item, Local} from './typedefs'; // ERROR: Local is not exported
import type {CjsNum} from './cjs_provider';

declare const user: User;
user.age as string; // ERROR

declare const item: Item;
item.label as string | null; // OK

1 as CjsNum; // OK
'' as CjsNum; // ERROR

import type {Box, Entry} from './templates';

({value: ''}) as Box<string>; // OK
declare const entry: Entry<'k'>;
entry.value as string; // ERROR
