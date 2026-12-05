declare class C {
  [key: string]: number;
}

class D extends C {
  q: number = 1; // OK
  p: string = ''; // ERROR: not a number, as the inherited indexer requires
}

declare class E {
  [k: string]: number;
}
declare class F extends E {
  [k: string]: string; // ERROR: not a number, as the inherited indexer requires
}
declare class G extends E {
  o?: number; // OK
  s?: string; // ERROR: not a number
}

declare class R {
  readonly [k: string]: number | string;
}
declare class S extends R {
  [k: string]: number; // OK
}
