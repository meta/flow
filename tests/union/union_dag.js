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
