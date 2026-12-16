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
}
