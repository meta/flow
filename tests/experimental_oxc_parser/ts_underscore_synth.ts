type _ = Array<number>;
declare function id<T>(x: T): T;
declare const cond: boolean;

const arr = cond ? [] : id<_>([1]); // ok: `id<_>([1])` is synthesizable in .ts
const okArr: Array<number> = arr;
