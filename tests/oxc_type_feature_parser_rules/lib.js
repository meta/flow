// Library definitions are parsed with the oxc rules too.
declare function libNamed(s: string): void; // ok
declare type LibCallback = string | () => void; // error
declare type LibIndexer = {[key: string]: number}; // ok
