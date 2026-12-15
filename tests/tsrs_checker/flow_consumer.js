// @flow

import { greet, type User } from './dep';

const u: User = { id: 2, name: 'Bob' };
const ok: string = greet(u);
const bad: number = greet(u); // Flow error: string incompatible with number

export { ok, bad };
