type T = { [key: string]: Class<null> }
var o: T = {};

// need use to force evaluation of ClassT type
o.p.foo;

declare var c: Class<(() => void) & {a: number, ...}>;
c.a; // error: no member of the intersection is an instance type

class A { static a: number = 1; }
class B { static b: string = ''; }
declare var d: Class<(A | number) & B>;
d.b; // ok: only the statics of the member that matched

type Id<X> = X;
type H<X> = Id<H<X>> & A;
declare var h: Class<H<string>>;
h.a as number; // ok, the member that expands back into the intersection is cut off
