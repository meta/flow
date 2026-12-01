// As in TypeScript, an unannotated generator's TNext is the intersection of what its `yield`s are
// expected to be and of the TNext of the iterables it delegates to, or unknown without any.

function* hinted() {
  const x: string = yield 1; // ok
}
hinted() as Generator<number, void, string>; // ok
hinted().next('a'); // ok
hinted().next(1); // error: number ~> string

function* unhinted() {
  const x = yield 1;
  x as unknown; // ok
  x as string; // error: unknown ~> string
}
unhinted().next(1); // ok
unhinted().next('a'); // ok

declare function inner(): Generator<number, string, void>;
function* delegating() {
  const r = yield* inner();
  r as string; // ok
}
delegating() as Generator<number, void, void>; // ok
delegating().next('a'); // error: string ~> void

function* both() {
  const x: string = yield 1;
  yield* inner();
}
both() as Generator<number, void, string & void>; // ok

// The value of a `yield` does not depend on the inferred TNext, so these are not cycles
declare function takesUnknown(x: unknown): Generator<number, void, void>;
function* yieldIntoDelegate() {
  const r = yield 1;
  yield* takesUnknown(r);
}

declare function startTask(): Generator<number, {id: number}, void>;
declare function joinTask(task: {id: number}): Generator<number, string, void>;
function* delegateIntoDelegate() {
  const task = yield* startTask();
  const result = yield* joinTask(task);
  result as string; // ok
}

declare function same<T>(x: T, y: T): void;
function* yieldIntoHint() {
  const a = yield 1;
  same(a, yield 2);
}

async function* asyncHinted() {
  const x: string = yield 1;
}
asyncHinted() as AsyncGenerator<number, void, string>; // ok
asyncHinted().next(1); // error: number ~> string
