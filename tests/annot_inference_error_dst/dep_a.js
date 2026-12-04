declare class A { p: number }
declare class B { q: string }
declare export const o: A & B;
export type P = typeof o.p; // ERROR
declare export const y: number;
