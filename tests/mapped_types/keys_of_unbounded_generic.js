function f<N>(): void {
  declare const v: N[keyof N]; // ok
  v as empty; // error: unknown ~> empty
}

type ValuesOf<N> = N[keyof N];
type ValueKeys<N> = {[K in ValuesOf<N>]: K}[ValuesOf<N>]; // ok

function g<N>(): void {
  type Keys = {[K in keyof N]: K}[keyof N]; // ok
  declare const k: Keys;
  k as keyof N; // ok
}

type StringKeys<P> = Values<{[K in keyof P]: P[K] extends string ? K : empty}>;
type StringProps<P> = Readonly<Pick<P, StringKeys<P>>>; // ok
({a: 'x'}) as StringProps<{a: string, b: number}>; // ok
({a: 1}) as StringProps<{a: string, b: number}>; // error: number ~> string
