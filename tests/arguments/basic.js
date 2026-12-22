// GitHub issue #8519: `arguments` is typed as `IArguments`, not `any` or `Array`.

function repro() {
  arguments.forEach(() => {}); // error: prop-missing on IArguments
  arguments.map((x: unknown) => x); // error: prop-missing on IArguments
  arguments.slice(); // error: prop-missing on IArguments
}

function validOps(fn: (...args: Array<unknown>) => void) {
  arguments as IArguments; // ok
  arguments.length as number; // ok
  arguments[0]; // ok (any)
  arguments.callee as Function; // ok
  const spread: Array<any> = [...arguments]; // ok (iterable)
  for (const x of arguments) {
    x;
  }
  Array.from(arguments); // ok
  Reflect.apply(fn, null, arguments); // ok
}

function invalidOps() {
  arguments as Array<any>; // error: IArguments ~> Array
  arguments.length as string; // error: number ~> string
}

function refinement(sideEffect: () => void) {
  if (typeof arguments[0] === 'string') {
    arguments[0] as string; // ok
    sideEffect();
    arguments[0] as number; // ok: invalidated back to any
  }
}
