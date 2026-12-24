// 14. Writable-method spread union and mixed Field & Method intersection emit Field
type SpreadA = {a: number, m?(x: string): number};
type SpreadB = {b: string, m?(x: number): string};
type SpreadAB = {...SpreadA, ...SpreadB};
declare const spreadMethods: SpreadAB;
const badSpreadPrint: number = spreadMethods; // ERROR: prints exact object type, not `?`
type InterSpreadB = {m?: number} & SpreadB;
declare const spreadInter: {...InterSpreadB};
const badInterPrint: number = spreadInter; // ERROR: prints exact object type, not `?`
