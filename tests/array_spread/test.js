var A = [1,2,3];
var B = [...A];
var C = [1,2,3];
B.sort((a, b) => a - b);
C.sort((a, b) => a - b);

var x: Array<string> = ['1', '2'];
var y: Array<string> = ['3', ...x];

// Spreading unions of arrays/tuples/iterables merges the resulting ArrayAT
// element types into a single union so mutating the result still passes.
{
  declare const ws: Array<number> | Array<string>;
  const vs = [...ws];
  vs.push(1); // OK
}

{
  declare const ws: [number] | [string];
  const vs = [...ws];
  vs.push(1); // OK
}

{
  declare const ws: Array<number> | Set<string>;
  const vs = [...ws];
  vs.push(1); // OK
}

{
  declare const ws: Array<number> | [string];
  const vs = [...ws];
  vs.push(1); // OK
}

{
  declare const ts: [number, string] | [boolean, null];
  const us: [number, string, 1] | [boolean, null, 1] = [...ts, 1]; // OK
}

{
  declare const ws: Array<number | boolean> | Array<number | string>;
  const dedup = [...ws];
  dedup[0] as empty; // Error: number, boolean, string (number reported once)
}

{
  declare const inter: ([1] | {a: 1}) & [2];
  const vs = [...inter];
  vs as [2]; // OK: the spread of the member that is an array
}
