/**
 * @format
 */

const a /*: string */ = 1; // ok

/*:: type T = number; */
const b: T = 1; // error: T is not declared

/*:: not valid code */
