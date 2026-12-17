type A<T: string> = T;
function f<T: string>(x: T): T {}
const g = <T: string>(x: T): T => x;
type B<T extends string> = T;
