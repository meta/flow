function test1() {
  declare const fn: <TArguments extends ReadonlyArray<unknown> = ReadonlyArray<any>, TReturn = any>(
    implementation?: (...args: TArguments) => TReturn
  ) => JestMockFn<TArguments, TReturn>

  type JestMockFn<TArguments extends ReadonlyArray<unknown>, TReturn> = {
    (...args: TArguments): TReturn,
  }

  function test<T>(): () => Promise<T> {
    return fn(() => new Promise(resolve => {})); // okay -- infers Promise<T>
  }
}

function test2() {
  declare function foo<Args extends Array<unknown>>(
    selector: (state: unknown, ...args: Args) => unknown,
    ...args: Args
  ): unknown;

  const x = foo(state => state); // okay
}

function test3() {
  declare const listeners: Readonly<Record<string, ReadonlyArray<number>>>;
  declare function addListener<K extends string>(
    event: K,
    listener: (...args: (typeof listeners)[K]) => unknown,
  ): void;
  addListener('change', x => {
    x as number; // okay
    x as string; // error
  });
}

function test4() {
  type Events = {change: [number], close: []};
  declare const event: keyof Events;
  declare function addListener<K extends keyof Events>(
    event: K,
    listener: (...args: Events[K]) => unknown,
  ): void;
  addListener(event, x => {
    x as number | void; // okay
  });
}

function test5() {
  declare function fn<TArguments extends ReadonlyArray<unknown>, TReturn>(
    implementation: (...args: TArguments) => TReturn,
  ): (...args: TArguments) => TReturn;
  const log: (level: string, ...args: ReadonlyArray<number>) => void = fn(
    (level, ...args) => {
      args as Array<number>; // okay
    },
  );
}

function test6<Args extends Iterable<unknown>>(
  f: (v: string, ...rest: Args) => void,
): (v: string, ...rest: Args) => void {
  return (v, ...args) => {
    args as Array<unknown>; // okay
    f(v, ...args); // okay
  };
}

function test7() {
  declare function f(strings: ReadonlyArray<string>, ...values: Array<unknown>): void;
  const g: typeof f = (...args) => {
    args[0] as ReadonlyArray<string>; // okay
    f(...args); // okay
  };
}

function test8() {
  declare function f(s: string, n: number): void;
  type F = (s: string, n: number) => unknown;
  type G = (s: string, n: number) => boolean;
  const g: F | G = (...args) => f(...args); // okay
}

function test9() {
  type Events = {a: [string], b: [number]};
  type Emit<K extends keyof Events> = (event: K, payload: Events[K][0]) => void;
  declare function emit<K extends keyof Events>(event: K, ...args: Events[K]): void;
  const f: Emit<'a'> | Emit<'b'> = (event, ...args) => emit(event, ...args); // okay
}

function test10() {
  declare function create<S extends ReadonlyArray<() => unknown>>(
    selectors: S,
    select: (...rest: {[K in keyof S]: ReturnType<S[K]>}) => void,
  ): void;
  function f(base: () => string, ...rest: Array<() => string>) {
    create([base, ...rest], (b, ...others) => {}); // okay
  }
}
