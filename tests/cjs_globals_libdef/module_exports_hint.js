// @flow

// Contextual typing from declared `module` libdef
module.exports.handler = req => {
  req as number; // OK
  req as string; // Error: incompatible-type
};
