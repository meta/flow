let xs: [number, string, boolean] = [0, "", true];
let [a, ...ys] = xs;
let [b, ...zs] = ys;
let c = zs[0]; // retain tuple info
let d = zs[1]; // error: run off the end

a as void; // error: number ~> void
b as void; // error: string ~> void
c as void; // error: boolean ~> void
d as void;

let [...e] = 0;

declare let arr :  [number|string];
[...arr] = [1]; // okay
[...arr] = [true]; // error boolean ~> number|string

declare const inter: ([number, 1] | {a: 1}) & [boolean, 2];
let [f, ...g] = inter;
g as [2]; // okay: the rest of the member that is an array
