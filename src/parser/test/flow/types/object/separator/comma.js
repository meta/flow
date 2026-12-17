type A = { a: string, b: number };
type B = {| a: string, |};
type C = { a: string, ... };
interface I { a: string, m(): void }
declare class D { a: string, static m(): void }
