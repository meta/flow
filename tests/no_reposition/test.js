// 1. Variable reference error stays at call/use AST loc without repositioning,
//    with References pointing to the underlying alias/definition loc rather than
//    a repositioned annot_loc on the variable declaration.
type Foo = {a: number};
declare const x: Foo;
declare function expectsString(s: string): void;
expectsString(x); // error: anchored at `x` in call, References at `type Foo` RHS

// 2. JSX RendersCompatibility prop mismatch anchors on the bad prop via LowerPropLoc
//    (both direct renders check and union speculation).
component Good() {
  return null;
}
component Other() {
  return null;
}
component Bad() {
  return null;
}
component Outer(ok: number, footer: renders Good) {
  return null;
}
component OuterUnion(ok: number, footer: renders Good | renders Other) {
  return null;
}

const badEl = <Bad />;
<Outer
  ok={1}
  footer={badEl} // error: anchored on `footer={badEl}`, not `<Outer`
/>;
<OuterUnion
  ok={1}
  footer={badEl} // error: anchored on `footer={badEl}`, not `<OuterUnion`
/>;

// The second union may match 'c' only while the first is still being tested.
type First<T> = {kind: 'a' | (Second<T>['kind'] & 'b')};
type Second<T> = {kind: 'd' | First<T>['kind']};
type Tagged<K> = {kind: K} | {kind: 'c', c: 2};
function recursiveTags<T>(
  left: Tagged<First<T>['kind'] | Second<T>['kind']>,
  right: Tagged<Second<T>['kind'] | First<T>['kind']>,
) {
  if (left.kind === 'c') left.c as 2;
  if (right.kind === 'c') right.c as 2;
}
