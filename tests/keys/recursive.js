type Id<X> = X;

type RecursiveIntersection<X> = Id<RecursiveIntersection<X>> & {a: 1, ...};
declare const k1: keyof RecursiveIntersection<string>;
k1 as 'a'; // OK
declare const o1: RecursiveIntersection<string>;
Object.keys(o1) as Array<'a'>; // OK
'a' as keyof RecursiveIntersection<string>; // OK

type RecursiveUnion<X> = Id<RecursiveUnion<X>> | {a: 1};
declare const k2: keyof RecursiveUnion<string>;
k2 as 'a'; // OK
declare const o2: RecursiveUnion<string>;
Object.keys(o2) as Array<'a'>; // OK
'b' as keyof RecursiveUnion<string>; // ERROR

type SelfKeyed = {[k: keyof SelfKeyed]: number};
declare const o3: SelfKeyed;
Object.keys(o3) as Array<empty>; // OK
declare const k3: keyof SelfKeyed;
const {length} = k3; // OK

// As in TypeScript, the key reads the type it keys through an intersection without its index
// signature, so the key is `'a'`, and the index signature is dropped.
type SelfKeyedIntersection = {[k: keyof (SelfKeyedIntersection & SelfKeyedIntersection)]: number, a: 1}; // ERROR
declare const o4: SelfKeyedIntersection;
Object.keys(o4) as Array<'a'>; // OK
