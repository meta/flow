import type {FromClass, FromInterface, BaseModule, Nested} from 'derived';

declare const a: FromClass;
a.base() as number;
a.base() as string; // ERROR

declare const b: FromInterface;
b.shape as string;
b.shape as number; // ERROR

declare const m: BaseModule;
m.make().base() as number;
m.make().base() as string; // ERROR

declare const n: Nested.FromNested;
n.base() as number;
n.base() as string; // ERROR
