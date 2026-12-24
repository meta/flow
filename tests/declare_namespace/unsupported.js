declare namespace unsupported_ns {
  if (true) {} // unsupported
  export const CONSTANT = 'foo'; // unsupported
  export default CONSTANT; // unsupported
  declare module.exports: {foo: string}; // unsupported
  import React from 'react'; // unsupported
}
