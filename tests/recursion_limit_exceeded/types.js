// Distinct finite nested object chains so structural subtyping recurses past
// `recursion_limit=20` here while terminating cleanly at the default `10000`.
type A0 = {readonly a: number};
type A1 = {readonly a: A0};
type A2 = {readonly a: A1};
type A3 = {readonly a: A2};
type A4 = {readonly a: A3};
type A5 = {readonly a: A4};
type A6 = {readonly a: A5};
type A7 = {readonly a: A6};
type A8 = {readonly a: A7};
type A9 = {readonly a: A8};
type A10 = {readonly a: A9};
type A11 = {readonly a: A10};
type A12 = {readonly a: A11};

type B0 = {readonly a: number};
type B1 = {readonly a: B0};
type B2 = {readonly a: B1};
type B3 = {readonly a: B2};
type B4 = {readonly a: B3};
type B5 = {readonly a: B4};
type B6 = {readonly a: B5};
type B7 = {readonly a: B6};
type B8 = {readonly a: B7};
type B9 = {readonly a: B8};
type B10 = {readonly a: B9};
type B11 = {readonly a: B10};
type B12 = {readonly a: B11};

export type DeepA = A12;
export type DeepB = B12;
export declare function takeDeepB(x: DeepB): void;
export declare const overloadedDeepB: ((x: DeepB) => void) &
  ((x: number) => void);
export declare const deepA: DeepA;
export declare const deepArrA: Array<DeepA>;
export declare const deepUnionA: DeepA | {readonly b: number};
export type Mapped<T> = {[K in keyof T]: T[K]};
export type CrossFileMapped<T> = Mapped<T>;
