class Foo {}
class Bar extends Foo {}

let tests = [
  function() {
    const x = new Bar();
    Object.getPrototypeOf(x) as Foo;
  },
];

function bounded<T extends Bar>(x: T) {
  Object.getPrototypeOf(x) as Foo;
}

Object.getPrototypeOf(1) as empty; // error: `Object` ~> empty

declare const u: {...} | null;
Object.getPrototypeOf(u) as empty; // errors: `Object` ~> empty, `null` is not supported

declare const i: null & {...};
Object.getPrototypeOf(i) as empty; // error: `Object` ~> empty

declare const n: null & void;
Object.getPrototypeOf(n); // error: all branches are incompatible

declare const s: (string | null) & Bar;
Object.getPrototypeOf(s) as Foo; // ok: the failed `string | null` branch adds nothing

type Id<X> = X;
type H<X> = Id<H<X>> & {...};
declare const h: H<string>;
Object.getPrototypeOf(h); // ok: the member that expands back into `H` is cut off
