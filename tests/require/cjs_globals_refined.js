// @flow

module.exports = {a: 1} as {a: number};
module.exports.a = 'wrong'; // Error: incompatible-type

module.exports = {a: 1} as {readonly a: number};
module.exports.a = 2; // Error: cannot-write

module.exports = null;
module.exports.foo = 1; // Error: incompatible-use

module.exports = {a: 1};
module.exports.b = 2; // Error: prop-missing

module.exports = {handler: (req: number) => {}} as {
  handler: (req: number) => void,
};
module.exports.handler = req => {
  req as number; // OK: contextual type from refined module.exports
  req as string; // Error: incompatible-type
};
