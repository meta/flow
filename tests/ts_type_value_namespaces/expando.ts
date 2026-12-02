// An assigned property does not make a function a type: `Array` below is the global type.
export function Array(): void {}
Array.extra = 1;
export const arr: Array<string> = [];
