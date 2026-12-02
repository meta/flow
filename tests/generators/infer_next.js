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

// Synthesizing another argument's hint must prepare a generator callback's inferred TNext.
declare function withValidator<T, S = string>(
  value: T,
  options: {label: S, validate?: (value: T) => Array<S> | Generator<S, void, void>},
): {value: T};
function generatorCallback() {
  const result = withValidator<string>('', {
    label: 'value',
    *validate(value: string) {
      yield value;
    },
  });
}

// Signature-only synthesis must not depend on a body that reads contextual parameters.
declare function validatorInner(value: string): Generator<string, void, void>;
function contextualGeneratorCallback() {
  const result = withValidator<string>('', {
    label: 'value',
    *validate(value) {
      yield* validatorInner(value);
    },
  });
}
