// Numeric literal class fields, methods, accessors, and statics
class A {
  0 = 1;
  1.0: string = 'one';
  1.5 = true;
  1e21: string = 'big';
  static 0 = 'static-zero';
  static 1(): boolean {
    return true;
  }
  2(x: number): string {
    return String(x);
  }
  get 3(): number {
    return 3;
  }
  set 3(v: number) {}
  readonly 4: number = 4;
  writeonly 5: string = 'five';
}
{
  const a = new A();
  a[0] as number; // OK
  a['0'] as number; // OK
  a[1] as string; // OK
  a['1'] as string; // OK
  a[1.5] as boolean; // OK
  a['1.5'] as boolean; // OK
  a[1e21] as string; // OK
  a['1e+21'] as string; // OK
  A[0] as string; // OK
  A[1]() as boolean; // OK
  a[2](1) as string; // OK
  a[3] as number; // OK
  a[3] = 10; // OK
  a[4] as number; // OK
  a[5] = 'ok'; // OK

  a[0] as empty; // ERROR
  a[1.5] as empty; // ERROR
  A[0] as empty; // ERROR
  A[1]() as empty; // ERROR
  a[2]('bad'); // ERROR
  a[3] as empty; // ERROR
  a[3] = 'bad'; // ERROR
  a[4] = 5; // ERROR: read-only
  a[5] as string; // ERROR: write-only
}

// Unsupported / ambiguous numeric and bigint keys in classes
class Bad {
  +0: number = 1; // ERROR: ambiguous numeric key with variance
  -1: string = 'a'; // ERROR: ambiguous numeric key with variance
  1e309 = 1; // ERROR: non-finite number literal
  1e309(): void {} // ERROR: non-finite number literal
  1n = 1; // ERROR: bigint key unsupported
  1n(): void {} // ERROR: bigint key unsupported
}

// Duplicate numeric / string keys
class Dup {
  0 = 1;
  '0' = 2; // ERROR: duplicate
  1.0 = 1;
  1 = 2; // ERROR: duplicate
}

// Readonly numeric property initialized in constructor
class ReadonlyCtorInit {
  readonly 0: string;
  constructor() {
    this[0] = 'ok'; // OK: readonly numeric key initialized in constructor
  }
  mutate() {
    this[0] = 'bad'; // ERROR: read-only outside constructor
  }
}
