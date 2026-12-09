declare class Box<T> {}
type Op<T, R> = (x: Box<T>) => Box<R>;
declare function pipe1<A>(op: Op<boolean, A>): void;

declare function makeValCond<T>(): {
  op: Op<T, T>,
  val: T extends unknown ? number : number,
};

declare function wrapArr<T, U>(src: {op: Op<T, T>, val: U}): {
  op: Op<T, T>,
  arr: Array<U>,
};

declare function takeArr<T, W>(
  arr: Array<string | W>,
  src: {op: Op<T, T>, arr: Array<W>},
): Op<T, T>;

declare function capture<W>(cb: (x: W) => W): W;

pipe1(
  takeArr(
    [
      capture(x => {
        type TX = typeof x;
        const a: TX = x;
        return a;
      }),
    ],
    wrapArr(makeValCond()),
  ),
);
