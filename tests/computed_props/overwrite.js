declare const s1: string;
const f1 = {foo: 'string', [s1]: 3}; // error: might overwrite
const f2 = {foo: 'string', bar: '', [s1]: 3}; // error: might overwrite

declare const s2: 'foo' | 'bar';
const f3 = {foo: 'string', [s2]: 3}; // ok: {foo: string | number, bar?: number}
f3.foo as string | number; // ok
f3.foo as string; // error: number ~> string
f3.bar as number | void; // ok
f3.bar as number; // error: undefined ~> number
const f4 = {baz: 'string', [s2]: 3}; // ok: {baz: string, foo?: number, bar?: number}
f4 as {baz: string, [key: StringPrefix<'foo'> | StringPrefix<'bar'>]: number}; // ok
