interface D { [k: string]: string; } // ERROR
declare class D { [k: string]: number; }

declare class E { static [k: string]: number; }
interface E { [k: string]: string; } // OK: the class indexer is static
