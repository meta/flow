//@flow

class C<T> {}

let x = new C(); // Error
let y: C<number> = new C(); // No error

// Union hint with subsumed members: prefer the more specific member regardless
// of union order, while still falling back when arguments disagree.
{
  class SearchableEntry<out TAuxiliaryData = unknown> {
    constructor(
      x: {uniqueID: string, title: string, auxiliaryData?: TAuxiliaryData},
    ) {}
  }
  class AbstractSearchSource<
    out TSearchableEntry extends SearchableEntry<unknown>,
    TOptions,
  > {}
  class StaticSearchSource<
    TSearchableEntry extends SearchableEntry<unknown> = SearchableEntry<unknown>,
  > extends AbstractSearchSource<TSearchableEntry, any> {
    constructor(entries: ReadonlyArray<TSearchableEntry>) {
      super();
    }
  }
  type TemplateEntry = {uid: string, text: string};

  const s1: AbstractSearchSource<SearchableEntry<TemplateEntry>, void> =
    new StaticSearchSource([
      new SearchableEntry<TemplateEntry>({uniqueID: '1', title: 'One'}),
      new SearchableEntry({uniqueID: '2', title: 'Two'}),
    ]); // ok

  const s2: AbstractSearchSource<SearchableEntry<TemplateEntry>, void> =
    new StaticSearchSource([
      new SearchableEntry({uniqueID: '2', title: 'Two'}),
      new SearchableEntry<TemplateEntry>({uniqueID: '1', title: 'One'}),
    ]); // ok

  const u1: SearchableEntry<unknown> | SearchableEntry<TemplateEntry> =
    new SearchableEntry({uniqueID: '2', title: 'Two', auxiliaryData: 123}); // ok: falls back to unknown

  const bad: AbstractSearchSource<SearchableEntry<TemplateEntry>, void> =
    new StaticSearchSource([
      new SearchableEntry<TemplateEntry>({uniqueID: '1', title: 'One'}),
      new SearchableEntry({uniqueID: '2', title: 'Two', auxiliaryData: 123}), // error: number ~> TemplateEntry
    ]);

  // Must not let `empty` hijack `string`
  const promises = [Promise.resolve('hello'), Promise.reject(new Error())];
  promises.push(new Promise(resolve => resolve('world'))); // ok

  // Must not prefer contravariant `unknown` over `string`
  declare function makeCb<T>(use: (x: T) => void): (x: T) => void;
  const cb: ((x: string) => void) | ((x: unknown) => void) = makeCb(x => {
    x.toUpperCase();
  }); // ok

  // Must not degrade another marker from a concrete bound to `any`
  class Pair<out A = unknown, out B = unknown> {}
  declare function mkPairCb<A, B>(f: (b: B) => void): Pair<A, B>;
  const pair: Pair<unknown, string> | Pair<string, any> = mkPairCb(b => {
    b as number; // error: string ~> number
  });

  // Must not narrow `Base` to `Sub` when neither is `unknown`
  class Base {
    a: number;
  }
  class Sub extends Base {
    b: string;
  }
  declare function produce<T>(
    init: (set: (v: T) => void) => void,
  ): ReadonlyArray<T>;
  const xs: ReadonlyArray<Base> | ReadonlyArray<Sub> = produce(set =>
    set(new Base()),
  ); // ok

  // Must not treat an already-constrained marker as vacuous
  declare function makePairWithArg<T, U>(x: T, cb: (u: U) => void): Pair<T, U>;
  const constrainedPair: Pair<unknown, string> | Pair<string, number> =
    makePairWithArg('hi', u => {
      u.toUpperCase();
    }); // ok

  // Must not degrade another vacuous marker to `any` or drop it
  declare function mkPair<T, U>(cb: (u: U) => void): Pair<T, U>;
  const anyPair: Pair<unknown, unknown> | Pair<string, any> = mkPair(u => {
    u as number; // error: unknown ~> number
  });
  declare function mkObj<T, U>(): {a: T, b: U};
  const droppedProp:
    | {readonly a: unknown, readonly b: unknown}
    | {readonly a: string} = mkObj(); // ok

  // Must not commit to a self-contradictory candidate
  declare function mkSamePair<T>(): Pair<T, T>;
  const samePair: Pair<unknown, unknown> | Pair<string, number> = mkSamePair(); // ok

  // Must not clobber later sibling constraints or argument/generic_value constraints
  declare class Box<out T> {}
  declare function mkTuple<T>(): Readonly<[Box<T>, T]>;
  const siblingTuple: Readonly<[Box<unknown> | Box<string>, number]> =
    mkTuple(); // ok
  declare function acceptArr<T>(accept: (x: Array<T>) => void, val: T): T;
  declare const arrAcceptor: (x: ReadonlyArray<unknown> | Array<string>) => void;
  acceptArr(arrAcceptor, 123); // ok
  declare function id<A>(a: A): A;
  declare function fromGeneric<T>(g: (x: number) => T): Array<T>;
  const fromGenericRes: ReadonlyArray<unknown> | Array<string> = fromGeneric(id); // ok

  // Look past `empty` upper bounds in union return hints regardless of order
  const promisesSwapped = [
    Promise.reject(new Error()),
    Promise.resolve('hello'),
  ];
  promisesSwapped.push(new Promise(resolve => resolve('world'))); // ok

  const promisesEmptyUnknown = [
    Promise.reject(new Error()),
    new Promise(() => {}),
  ];
  promisesEmptyUnknown.push(new Promise(resolve => resolve('world'))); // ok

  declare function mkBoxCb<T>(cb: (set: (v: T) => void) => void): Box<T>;
  const emptyUnknownString: Box<empty> | Box<unknown> | Box<string> = mkBoxCb(
    set => set('world'),
  ); // ok

  // Must not let lookahead escape a type-parameter bound that `empty` satisfied
  declare function mkBoundedBox<T extends number>(): Readonly<[T, Box<T>]>;
  const boundedEmptyStr: Readonly<[unknown, Box<empty> | Box<string>]> =
    mkBoundedBox(); // ok
  const boundedEmptyUnk: Readonly<[unknown, Box<empty> | Box<unknown>]> =
    mkBoundedBox(); // ok

  // Must not let lookahead constrain unrelated markers and clobber later siblings
  declare function mkObjSibling<A, B>(): Readonly<[{a: A, b: B}, B]>;
  const siblingNoClobber1: Readonly<
    [
      {readonly a: empty, ...} | {readonly a: unknown, readonly b: string, ...},
      number,
    ],
  > = mkObjSibling(); // ok
  const siblingNoClobber2: Readonly<
    [
      {readonly a: empty, ...} | {readonly a: string, readonly b: string, ...},
      number,
    ],
  > = mkObjSibling(); // ok
  declare function mkFnSibling<A, B>(): Readonly<[(b?: B) => A, B]>;
  const fnSiblingNoClobber: Readonly<
    [(() => empty) | ((b: string) => unknown), number],
  > = mkFnSibling(); // ok
}
