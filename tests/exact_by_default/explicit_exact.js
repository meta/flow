//@flow

const exact: {foo: number} = {foo: 3};
const alsoExact: {| foo: number |} = exact; // Error, explicit exact syntax is unsupported
