declare const d1: DefaultedFirst;
d1.a as string;
d1.b as number;
declare const d2: DefaultedFirst<number>;
d2.a as number;
d2.a as string; // ERROR

declare const m1: MonoFirst;
m1.a as string;
m1.b as number;
declare const m2: MonoFirst<number>;
m2.a as string; // ERROR

declare const p: Partial2<boolean>;
p.a as boolean;
p.b as number;
p.c as boolean;
p.c as string; // ERROR

declare const s: ShorterFirst<boolean, string>;
s.a as boolean;
s.b as string;
s.c as boolean;
s.b as number; // ERROR
