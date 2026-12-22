function f() {
  const a = [...arguments]; // Error: IArguments is not ReadonlyArray
  g(...arguments); // Error: IArguments is not ReadonlyArray
  g.apply(null, arguments); // Ok: IArguments satisfies ArrayLike
}

function g() {}
