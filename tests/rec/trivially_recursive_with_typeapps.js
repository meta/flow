type T1<X> = T1<X> // error: cyclic
type T2<X> = ?T2<X> // error: cyclic
type T3<X> = string | (string & T3<X>); // error: cyclic
type T4<X> = T5<X>;
type T5<X> = string | T4<X>; // error: cyclic

function reposTest(t1: T1<string>, t2: T2<number>) {
    t1; // ok
    t2; // ok
}

// Recursion through a deferred position is not cyclic.
type List<T> = {next: ?List<T>};
type Tree<T> = T | Array<Tree<T>>;
type J<T> = T | {[k: string]: J<T>};
type Flatten<T> = T extends ReadonlyArray<infer V> ? Flatten<V> : T;
declare const flat: Flatten<Array<Array<number>>>;
flat as number; // ok
type Bounded = (<T extends Bounded>(x: T) => void) | null; // ok: bounds are deferred
