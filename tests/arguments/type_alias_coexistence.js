// Type alias named `arguments` coexists with function-scoped value `arguments`,
// regardless of read order inside the function.
type arguments = string;

function typeBeforeValue() {
  const s: arguments = 'hello'; // ok: type alias
  const a: IArguments = arguments; // ok: function arguments
  arguments.forEach(() => {}); // error: prop-missing
}

function valueBeforeType() {
  const a: IArguments = arguments; // ok: function arguments
  const s: arguments = 'hello'; // ok: type alias (not shadowed by value read above)
  const n: arguments = 123; // error: number ~> string
}
