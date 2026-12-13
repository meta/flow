let n = 0;
0 as n;
[0] as Array<n>;

class C {}
class D {}
declare const CorD: typeof C | typeof D;
new C() as CorD; // error: a union of classes is not a type
