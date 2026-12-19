// A union that the members of a union share is concretized once.
type U0 = 1 | 2;
type U1 = U0 | U0;
type U2 = U1 | U1;
type U3 = U2 | U2;
type U4 = U3 | U3;
type U5 = U4 | U4;
type U6 = U5 | U5;
type U7 = U6 | U6;
type U8 = U7 | U7;
type U9 = U8 | U8;
type U10 = U9 | U9;
type U11 = U10 | U10;
type U12 = U11 | U11;
type U13 = U12 | U12;
type U14 = U13 | U13;
type U15 = U14 | U14;
type U16 = U15 | U15;
type U17 = U16 | U16;
type U18 = U17 | U17;
type U19 = U18 | U18;
type U20 = U19 | U19;
type U21 = U20 | U20;
type U22 = U21 | U21;
type U23 = U22 | U22;
type U24 = U23 | U23;
type U25 = U24 | U24;
type U26 = U25 | U25;
type U27 = U26 | U26;
type U28 = U27 | U27;
type U29 = U28 | U28;
type U30 = U29 | U29;
declare const u: U30;
u + 1; // ok
new u(); // error

// The same with an annotation of the shared union, which repositions the union and its member
// `A & B` anew each time it is reached.
declare class A {
  a: 1;
}
declare class B {
  b: 1;
}
type V0 = A & B;
type V1 = V0 | (A & B) | V0;
type V2 = V1 | (A & B) | V1;
type V3 = V2 | (A & B) | V2;
type V4 = V3 | (A & B) | V3;
type V5 = V4 | (A & B) | V4;
type V6 = V5 | (A & B) | V5;
type V7 = V6 | (A & B) | V6;
type V8 = V7 | (A & B) | V7;
type V9 = V8 | (A & B) | V8;
type V10 = V9 | (A & B) | V9;
type V11 = V10 | (A & B) | V10;
type V12 = V11 | (A & B) | V11;
type V13 = V12 | (A & B) | V12;
type V14 = V13 | (A & B) | V13;
type V15 = V14 | (A & B) | V14;
type V16 = V15 | (A & B) | V15;
type V17 = V16 | (A & B) | V16;
type V18 = V17 | (A & B) | V17;
type V19 = V18 | (A & B) | V18;
type V20 = V19 | (A & B) | V19;
type V21 = V20 | (A & B) | V20;
type V22 = V21 | (A & B) | V21;
type V23 = V22 | (A & B) | V22;
type V24 = V23 | (A & B) | V23;
type V25 = V24 | (A & B) | V24;
type V26 = V25 | (A & B) | V25;
type V27 = V26 | (A & B) | V26;
type V28 = V27 | (A & B) | V27;
type V29 = V28 | (A & B) | V28;
type V30 = V29 | (A & B) | V29;
declare const v: V30;
v['a']; // ok

// When Object.keys narrows the opaque indexer, its result still shares these bounds.
declare opaque type K0: string;
declare opaque type K1: string;
declare opaque type K2: string;
declare opaque type K3: K2 | K1 | K0;
declare opaque type K4: K3 | K2 | K1;
declare opaque type K5: K4 | K3 | K2;
declare opaque type K6: K5 | K4 | K3;
declare opaque type K7: K6 | K5 | K4;
declare opaque type K8: K7 | K6 | K5;
declare opaque type K9: K8 | K7 | K6;
declare opaque type K10: K9 | K8 | K7;
declare opaque type K11: K10 | K9 | K8;
declare opaque type K12: K11 | K10 | K9;
declare opaque type K13: K12 | K11 | K10;
declare opaque type K14: K13 | K12 | K11;
declare opaque type K15: K14 | K13 | K12;
declare opaque type K16: K15 | K14 | K13;
declare opaque type K17: K16 | K15 | K14;
declare opaque type K18: K17 | K16 | K15;
declare opaque type K19: K18 | K17 | K16;
declare opaque type K20: K19 | K18 | K17;
declare opaque type K21: K20 | K19 | K18;
declare opaque type K22: K21 | K20 | K19;
declare opaque type K23: K22 | K21 | K20;
declare opaque type K24: K23 | K22 | K21;
declare opaque type K25: K24 | K23 | K22;
declare opaque type K26: K25 | K24 | K23;
declare opaque type K27: K26 | K25 | K24;
declare opaque type K28: K27 | K26 | K25;
declare opaque type K29: K28 | K27 | K26;
declare opaque type K30: K29 | K28 | K27;
declare const dict: {[key: K30]: number};
Object.keys(dict);
