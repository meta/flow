type X = string | number;
// Error: export type { type X }
export type {type X}; // ERROR
