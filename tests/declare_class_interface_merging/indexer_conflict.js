interface D { [k: string]: string; } // ERROR
declare class D { [k: string]: number; }

declare class E { static [k: string]: number; }
interface E { [k: string]: string; } // OK: the class indexer is static

// Distinct indexer keys across merged declarations are allowed (matching TS)
declare class F { [index: number]: number; }
interface F { [k: string]: string; } // OK

// Multiple indexers on one declaration: conflict on matching key is caught, distinct key is allowed
declare class G { [k: string]: string; [index: number]: number; }
interface G { [k: string]: boolean; } // ERROR: boolean ~> string

// Ignored literal indexer alongside valid indexers does not cause a merge conflict
declare class H { [k: 'a']: boolean; [k: string]: string; } // ERROR: literal-dictionary-key
interface H { [k: string]: string; } // OK

// Equivalent aliased keys across merged declarations still conflict on value type
type StrKey = string;
interface I { [k: StrKey]: string; } // ERROR: string ~> number
interface I { [k: string]: number; }

// String mapping, parameterized opaque, branded, and empty keys match accurately
interface M3 { [k: Uppercase<string>]: string; }
interface M3 { [k: Uppercase<string>]: number; } // ERROR: number ~> string

interface M3Distinct { [k: Uppercase<string>]: string; }
interface M3Distinct { [k: Lowercase<string>]: number; } // OK: distinct string mapping kinds

opaque type ParamKey<T> = string;
interface M4 { [k: ParamKey<string>]: string; }
interface M4 { [k: ParamKey<string>]: number; } // ERROR: number ~> string

interface M5 { [k: string & {__brand: 1}]: string; }
interface M5 { [k: string & {__brand: 1}]: number; } // ERROR: number ~> string

interface M6 { [k: keyof {}]: string; }
interface M6 { [k: empty]: number; } // ERROR: number ~> string

// 3+ merged declarations: conflicts between later declarations are caught even when the first has no matching indexer
declare class M7 { foo(): void; }
interface M7 { [k: string]: number; }
interface M7 { [k: string]: string; } // ERROR: string ~> number

interface M8 { [index: number]: number; }
interface M8 { [k: string]: number; }
interface M8 { [k: string]: string; } // ERROR: string ~> number

// A key keeps its members that are not literal, which still conflict
interface P { [k: 'a' | string]: string; } // OK: `'a' | string` is `string`
interface P { [k: string]: number; } // ERROR: number ~> string

type PLit = 'a' | number;
interface Q { [k: PLit]: string; } // ERROR: literal-dictionary-key
interface Q { [k: number]: number; } // ERROR: number ~> string
interface Q { [k: 'a']: number; } // ERROR: literal-dictionary-key, but no conflict
