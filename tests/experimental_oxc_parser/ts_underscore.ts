type _ = number;
declare function id<T>(x: T): T;

const okTs: number = id<_>(1);
const badTs: string = id<_>('hello'); // error: `_` is explicit type alias `number` in .ts
