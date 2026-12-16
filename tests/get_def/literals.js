// @flow

"m#Foo";
// ^

"foo";
// ^

`foo`;
// ^

declare const bar: string;
`foo ${bar}`;
//      ^

declare function foobar(parts: TemplateStringsArray): void;
foobar`foo`;
//      ^

foobar`foo`;
// ^

123456;
// ^

false;
// ^

null;
// ^

123456n;
// ^

/foobar/;
// ^
