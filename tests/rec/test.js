class P<X> { x: X; } // this is like Promise

type Pstar<X> = X | Pstar<P<X>>; // error: cyclic

var p: P<number> = new P;
p.x as string; // error

var pstar: Pstar<number> = 0; // OK
pstar as number; // ok: the cyclic reference is `any`


pstar = p; // OK
pstar.x as string; // error

pstar = new P as P<P<number>>; // OK
pstar.x as string; // error
