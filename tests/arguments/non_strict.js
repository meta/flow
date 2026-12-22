// Non-strict mode edge cases: shadowing, assignment, and delete.

function paramShadow(arguments: number) {
  arguments as number; // ok
  class C {
    x: number = arguments; // ok: refers to param, not implicit arguments
  }
}

function localVarShadow() {
  var arguments = 1;
  arguments as number; // ok
}

function defaultSeesImplicit(a: IArguments = arguments) {
  var arguments = 1;
  a as IArguments; // ok
  arguments as number; // ok
}

function arguments() {
  arguments as IArguments; // ok: implicit arguments shadows function name
  arguments.forEach(() => {}); // error: prop-missing
}

const namedExpr = function arguments() {
  arguments as IArguments; // ok: implicit arguments shadows function expression name
  arguments.forEach(() => {}); // error: prop-missing
};

function reassign() {
  arguments = 1; // error: reassign-const (def_loc is signature header)
}
