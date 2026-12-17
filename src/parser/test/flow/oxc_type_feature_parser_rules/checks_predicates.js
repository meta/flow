function f(x: mixed): boolean %checks {}
declare function g(x: mixed): boolean %checks(typeof x === 'string');
const h = (x: mixed): %checks => typeof x === 'string';
function i(x: mixed): x is string {}
