// @flow

// Contextual typing from declared `exports` libdef
exports.handler = req => {
  req as number; // OK
  req as string; // Error: incompatible-type
};
