import {
  inferredIncomp,
  inferredNum,
  inferredNumStrLit,
  inferredOpaque,
  inferredStr,
} from './lookup';

inferredNum as number; // OK
inferredNum as string; // ERROR: number ~> string
inferredNumStrLit as number; // OK
inferredNumStrLit as string; // ERROR: number ~> string
inferredStr as string; // OK
inferredStr as number; // ERROR: string ~> number
inferredIncomp.a as number; // OK
inferredIncomp.b as string; // OK
inferredIncomp.c; // ERROR: property `c` missing on both
inferredOpaque as number | string; // OK: opaque keys in annotation inference return union
inferredOpaque as number; // ERROR: string ~> number
