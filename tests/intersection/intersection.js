function bar(x: Error & {type:number, ...}): number {
    return x.type;
}

type Overloaded = {(x: number): string, (x: string): number};
declare const withProps: Overloaded & {m: 1, f(): 1};
declare const callable: Overloaded & ((x: boolean) => 1);
declare const oneOrTwo: 1 | 2;
match (oneOrTwo) {
  withProps.m => {} // ok
  2 => {}
}
const fromMethod = withProps.f();
match (oneOrTwo) {
  fromMethod => {} // ok
  2 => {}
}
const fromCall = callable(true);
match (oneOrTwo) {
  fromCall => {} // ok
  2 => {}
}
