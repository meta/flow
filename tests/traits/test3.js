declare class A { a: number }
declare class B { b: string }

declare const literals: 'a' | 'b';
declare class L mixins literals {} // error x2: each member is not a class

declare const classOrNumberAndB: (typeof A | number) & typeof B;
declare class I mixins classOrNumberAndB {}
(new I).b as string;
(new I).a; // error: only `B` is mixed in

type Id<X> = X;
type H<X> = Id<H<X>> & typeof A;
declare const recursive: H<string>;
declare class R mixins recursive {} // error: `H<string>` is `empty`
