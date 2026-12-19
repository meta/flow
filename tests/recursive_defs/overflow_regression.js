// @flow

type Rec = null | Rec;

type State = {
  data: ?Rec,
};

declare function useState<S>(x: S): $ReactDeepReadOnly<S>;

function Foo(s: State) {
  const state = useState<State>(s);
  const data = state.data;
}

type Tag<T> = {kind: T & ('a' | Tag<T>['kind'])}; // ERROR: recursive definition

function refine<T extends string>(x: Tag<T> | {kind: 'c'}): void {
  if (x.kind === 'c') {
    x.kind;
  }
}
