// Error: both annotation and initializer
declare const e: string = 'hello'; // ERROR

// Error: non-literal initializer
declare const f = 1 + 2; // ERROR

// Error: missing both annotation and initializer
declare const h; // ERROR

// Error: destructuring
declare const [g] = 'foo'; // ERROR
