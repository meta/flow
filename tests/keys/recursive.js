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
