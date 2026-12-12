// @flow

function id<T>(x: T): T {
  return x;
}

// CommonJS export assignments work without builtin `module` / `exports`
exports.fromExports = id(1) as number;
module.exports.fromModuleExports = id('a') as string;

// Non-export uses of CJS globals fail with cannot-resolve-name
global; // Error: cannot-resolve-name
module.id; // Error: cannot-resolve-name
require.resolve('./A'); // Error: cannot-resolve-name
exports.fromExports; // Error: cannot-resolve-name
module.exports.fromModuleExports; // Error: single cannot-resolve-name on `module`
type TM = typeof module; // Error: cannot-resolve-name
type TE = typeof exports; // Error: cannot-resolve-name
type TR = typeof require; // Error: cannot-resolve-name
type TG = typeof global; // Error: cannot-resolve-name

// Shadowed locals keep normal typechecking and contextual hints
function testShadowed() {
  const module: {exports: number} = {exports: 1};
  module.exports = 'bad'; // Error: incompatible-type
  const exports: {fn: (x: number) => number} = {fn: x => x};
  exports.fn = x => x + 1; // OK: contextual hint from local `exports`
  exports.fn = (x: string) => 1; // Error: incompatible-type
}
