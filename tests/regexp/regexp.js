var patt=/Hello/g
var match:number = patt.test("Hello world!");

declare const regExp: RegExp;
regExp[Symbol.matchAll] as (str: string) => Iterator<RegExp$matchResult>; // error: the method's `this` is `RegExp`
regExp[Symbol.match] as (str: string) => Iterator<RegExp$matchResult>; // error: the method's `this` is `RegExp` and it returns `RegExpMatchArray | null`

var escaped: string = RegExp.escape("hello[world]");

// `RegExpStringIterator<T>` is covariant in `T`, as in TypeScript.
const matches = "abc".matchAll(/b/g);
matches as Iterator<RegExpExecArray | null>; // ok: `Iterator`'s element type is covariant
matches as RegExpStringIterator<RegExpExecArray | null>; // ok
matches as RegExpStringIterator<Array<string>>; // ok: `RegExpExecArray` extends `Array<string>`

// As in TypeScript, the pattern must be a `RegExp`.
"abc".matchAll("b"); // error
declare const pattern: string | RegExp;
"abc".matchAll(pattern); // error
"abc".matchAll(1); // error

// The locale methods also take `Intl.LocalesArgument`.
"a".localeCompare("b", new Intl.Locale("en"), {sensitivity: "base"}) as number; // ok
declare const collatorOptions: Intl$CollatorOptions;
"a".localeCompare("b", undefined, collatorOptions) as number; // ok
declare const locales: ReadonlyArray<string>;
"a".toLocaleUpperCase(locales) as string; // ok
"a".toLocaleLowerCase(1); // error
