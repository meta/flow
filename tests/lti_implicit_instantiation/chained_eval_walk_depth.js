import * as React from 'react';

// Chained marker-free `EvalT` destructors (such as a multi-branch nested conditional type over an
// indexed access on `Pick` + `Defaultize`) must not consume `walk.rs` depth on each `EvalT` step.
opaque type FragmentType = unknown;
type FragmentRef<T> = {readonly $fragmentSpreads: T['$fragmentType'], ...};
type OmitProp<P extends {...}, K extends keyof any> = Pick<P, Exclude<keyof P, K>>;
type MapProps<P> = {[K in keyof P]: MapProp<P[K]>};
type MapProp<T> = [readonly t: T] extends [readonly t: {readonly $fragmentType: empty, ...}]
  ? T
  : [readonly t: T] extends [readonly t: ?{readonly $fragmentType: empty, ...}]
    ? ?T
    : [readonly t: T] extends [readonly t: {readonly $fragmentType: FragmentType, ...}]
      ? FragmentRef<T>
      : [readonly t: T] extends [readonly t: ?{readonly $fragmentType: FragmentType, ...}]
        ? ?FragmentRef<NonNullable<T>>
        : [readonly t: T] extends [readonly t: ReadonlyArray<infer V extends {readonly $fragmentType: FragmentType, ...}>]
          ? ReadonlyArray<FragmentRef<V>>
          : [readonly t: T] extends [readonly t: ?ReadonlyArray<infer V extends {readonly $fragmentType: FragmentType, ...}>]
            ? ?ReadonlyArray<FragmentRef<V>>
            : [readonly t: T] extends [readonly t: ReadonlyArray<?infer V extends {readonly $fragmentType: FragmentType, ...}>]
              ? ReadonlyArray<?FragmentRef<NonNullable<V>>>
              : [readonly t: T] extends [readonly t: ?ReadonlyArray<?infer V extends {readonly $fragmentType: FragmentType, ...}>]
                ? ?ReadonlyArray<?FragmentRef<NonNullable<V>>>
                : T;

type WrappedContainer<C extends component(...empty)> =
  component(...MapProps<OmitProp<React.ComponentProps<C>, 'relay'>>);

class Handler extends React.Component<Readonly<{isVisible: boolean, relay: unknown}>> {
  static defaultProps: {isVisible: boolean} = {isVisible: true};
  ping(): void {}
}

declare const Container: WrappedContainer<typeof Handler>;
declare const ref: React.ElementRef<typeof Container>;
if (ref != null) {
  ref.ping(); // ok
}
ref as Handler | null; // ok
ref as empty; // error: Handler ~> empty and null ~> empty (not unknown)

// Deep marker-free chained `EvalT` in upper position (`walk_to_eval`).
type Chain35<T> =
  T extends 1 ? empty : T extends 2 ? empty : T extends 3 ? empty : T extends 4 ? empty :
  T extends 5 ? empty : T extends 6 ? empty : T extends 7 ? empty : T extends 8 ? empty :
  T extends 9 ? empty : T extends 10 ? empty : T extends 11 ? empty : T extends 12 ? empty :
  T extends 13 ? empty : T extends 14 ? empty : T extends 15 ? empty : T extends 16 ? empty :
  T extends 17 ? empty : T extends 18 ? empty : T extends 19 ? empty : T extends 20 ? empty :
  T extends 21 ? empty : T extends 22 ? empty : T extends 23 ? empty : T extends 24 ? empty :
  T extends 25 ? empty : T extends 26 ? empty : T extends 27 ? empty : T extends 28 ? empty :
  T extends 29 ? empty : T extends 30 ? empty : T extends 31 ? empty : T extends 32 ? empty :
  T extends 33 ? empty : T extends 34 ? empty : T extends 35 ? empty : T;
declare function inferFromUpper<T>(cb: (x: {readonly v: T}) => void): T;
const u = inferFromUpper((_x: Chain35<{readonly v: number}>) => {});
u as number; // ok
u as empty; // error: number ~> empty

// Deep (>16) acyclic `AnnotT`/`OpenT` alias chain resolved without truncation.
type A0 = {readonly v: string};
type A1 = A0; type A2 = A1; type A3 = A2; type A4 = A3; type A5 = A4;
type A6 = A5; type A7 = A6; type A8 = A7; type A9 = A8; type A10 = A9;
type A11 = A10; type A12 = A11; type A13 = A12; type A14 = A13; type A15 = A14;
type A16 = A15; type A17 = A16; type A18 = A17; type A19 = A18; type A20 = A19;
const a = inferFromUpper((_x: A20) => {});
a as string; // ok
a as empty; // error: string ~> empty
