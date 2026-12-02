import type { Label, Count } from "merged";
import { C, f } from "merged";
import { Outer } from "./exporter";
import type { Keyed } from "keyed";
import { key } from "keyed";

C.label as string;
C.label as number; // ERROR
f.count as number;
f.count as string; // ERROR

"" as Label;
0 as Label; // ERROR
0 as Count;
"" as Count; // ERROR

"" as Outer.Label;
0 as Outer.Label; // ERROR

declare const k: Keyed;
k[key]() as string;
k[key]() as number; // ERROR
