const arr1 = [1];
const result1_0: Array<number> = arr1.flat(); // OK
const result1_1: Array<string> = arr1.flat(); // Error
const result1_2: ReadonlyArray<number> = arr1.flat(); // OK
const result1_3: ReadonlyArray<string> = arr1.flat(); // Error

const arr2: Array<Array<number>> = [[1]];
const result2_0: Array<number> = arr2.flat(); // OK
const result2_1: Array<string> = arr2.flat(); // Error
const result2_2: Array<Array<number>> = arr2.flat(0); // OK
const result2_3: Array<number> = arr2.flat(0); // Error
const result2_4: Array<number> = arr2.flat(1); // OK
const result2_5: Array<string> = arr2.flat(1); // Error

const arr3: Array<Array<Array<number>>> = [[[1]]];
const result3_0: Array<Array<number>> = arr3.flat(); // OK
const result3_1: Array<number> = arr3.flat(); // Error

const result3_2: Array<number> = arr3.flat(2); // OK
const result3_3: ReadonlyArray<unknown> = arr3.flat(2); // OK

// A nonliteral depth may leave nested arrays in the result.
const x: number = 1;
const result2_6: Array<number> = arr2.flat(x); // Error - don't support this
const result2_7: Array<unknown> = arr2.flat(x); // Error

const arr4 = [1, [2]];
const result4_0: Array<number> = arr4.flat(); // ok
const result4_1: Array<Array<number>> = arr4.flat(); // Error - should be flattened to Array<number>
// But we can say it's a `ReadonlyArray<unknown>`
const result4_3: ReadonlyArray<unknown> = arr4.flat(); // OK
