// @flow

declare function expectStr(x: string): void;
declare function expectNum(x: number): void;
declare function expectBool(x: boolean): void;
declare function expectPair(p: [string, number]): void;
declare function getMaybeTuple(): ?[string, {id: number}, boolean];
declare function takeTwo(a: string, b: number): void;

// 1. Unannotated array of tuples iterated via for-of
const cases = [
  ['a', 1],
  ['b', 2],
];
for (const [label, count] of cases) {
  expectStr(label);
  expectNum(count);
}

// 2. Destructuring from conditional & nullish coalesce
function destruct(flag: boolean) {
  const [s, n] = flag ? ['x', 1] : ['y', 2];
  expectStr(s);
  expectNum(n);

  const [name, obj, ok] = getMaybeTuple() ?? ['default', null, false];
  expectStr(name);
  expectBool(ok);
  if (obj != null) {
    expectNum(obj.id);
  }
}

// 3. Empty array populated by .push([a, b])
function pushPairs() {
  const pairs = [];
  pairs.push(['k1', 10]);
  pairs.push(['k2', 20]);
  for (const [k, v] of pairs) {
    expectStr(k);
    expectNum(v);
  }
}

// 4. Inline array of tuples chained with .map / .filter
const mapped = [
  ['x', 1],
  ['y', 2],
].map(([k, v]) => {
  expectStr(k);
  expectNum(v);
  return k;
});

const projected: Array<string> = [
  ['ok', true],
  ['bad', false],
]
  .filter(item => item[1])
  .map(item => item[0]);

// 5. Arrow callback returning tuple (chained with .sort / new Map)
declare const names: Array<string>;
const sorted = names
  .map(name => [name, name.length])
  .sort((a, b) => a[1] - b[1])
  .map(pair => pair[0]);
sorted as Array<string>;

// 6. Spread of local tuple into call
const callArgs = ['hi', 42];
takeTwo(...callArgs);

// 7. Shallow-cloning an existing tuple
declare const existingPair: [string, number];
const clonedPair = [...existingPair];
expectPair(clonedPair);

// 8. Negative: homogeneous mutable array must NOT become a tuple
function negMutated(idx: number) {
  const items = ['a', 'b', 'c'];
  items[idx] = 'd';
  expectStr(items[0]);
}

// 9. Negative: object-literal list with different optional fields must NOT become a tuple
declare function takeConfigs(xs: Array<{text: string, onPress?: () => void}>): void;
takeConfigs([{text: 'Cancel'}, {text: 'OK', onPress: () => {}}]);

// 10. Negative: unblamed or index-mutated push accumulator must NOT be annotated
function negPushMutated() {
  const rows = [];
  rows.push(['a', 1]);
  rows[1] = 'total';
}

// 11. Direct invalid-tuple-arity (1-tuple via var & new Map via var)
declare function setSort(opts: [readonly option: {key: string}]): void;
const sortOpts = [{key: 'name'}];
setSort(sortOpts);
const kvEntries = [
  ['a', 1],
  ['b', 2],
];
const kvMap = new Map(kvEntries);
kvMap as Map<string, number>;

// 12. Two-step for-of destructuring + .sort() on Array<[string, number]>
function twoStepAndSort() {
  const rows = [
    ['b', 2],
    ['a', 1],
  ];
  rows.sort((x, y) => x[1] - y[1]);
  for (const row of rows) {
    const [k, v] = row;
    expectStr(k);
    expectNum(v);
  }
}

// 13. Generic helper with value-reference array arg (computed / useValues pattern)
type Getter<V> = () => V;
declare function computed<
  V,
  Getters extends ReadonlyArray<Getter<unknown>>,
>(
  fn: (v: {[K in keyof Getters]: ReturnType<Getters[K]>}) => V,
  deps: Getters,
): V;
declare const getStr: Getter<string>;
declare const getNum: Getter<number>;
computed(([s, n]) => {
  expectStr(s);
  expectNum(n);
  return true;
}, [getStr, getNum]);

// 14. Unannotated helper & async function returning tuples
function makePair(flag: boolean) {
  return flag ? ['a', 1] : ['b', 2];
}
const [ps, pn] = makePair(true);
expectStr(ps);
expectNum(pn);

async function fetchPair() {
  return [getStr(), getNum()];
}
async function useFetchPair() {
  const [fs, fn_] = await fetchPair();
  expectStr(fs);
  expectNum(fn_);
}

// 15. Homogeneous call spread + optional chaining + undefined (not void)
declare function takeThreeNullsAndStr(
  a: ?string,
  b: ?number,
  c: ?boolean,
  d: string,
): void;
const nulls = [null, null, null];
takeThreeNullsAndStr(...nulls, 'end');

declare const maybeObj: ?{val: number};
const optRows = [
  ['a', maybeObj?.val],
  ['b', undefined],
];
for (const [k, v] of optRows) {
  expectStr(k);
  if (v != null) {
    expectNum(v);
  }
}

// 16. Bare `return;` in .map callback must include `undefined`
declare const maybeNames: Array<?string>;
const maybePairs = maybeNames.map(name => {
  if (name == null) {
    return;
  }
  return [name, name.length];
});
for (const p of maybePairs) {
  if (p != null) {
    expectStr(p[0]);
    expectNum(p[1]);
  }
}

// 17. Negative: reassigned `let` binding must NOT be annotated as a tuple
declare function getStrOrNumArr(): Array<string | number>;
function negReassignedLet() {
  let pair = ['a', 1];
  expectPair(pair);
  pair = getStrOrNumArr();
  return pair;
}

// 18. Trailing line comment on `as const` tuple must stay valid syntax,
//     and switch with `break` must include `undefined` in return type
function trailingCommentAndSwitch(flag: boolean, x: number) {
  const [a, b] = [getStr(), getNum()] // trailing comment
  ;
  expectStr(a);
  expectNum(b);

  function switchWithBreak(k: number, stop: boolean) {
    switch (k) {
      case 1:
        if (stop) break;
        return ['a', 1];
      default:
        return ['b', 2];
    }
  }
  const [swS, swN] = switchWithBreak(x, flag) ?? ['x', 0];
  expectStr(swS);
  expectNum(swN);
}

// 19. Negative: self-slice on 1D tuple & inner-row push must NOT be annotated
function negSliceAndInnerPush(cond: boolean) {
  let pair = ['a', 1];
  if (cond) takeTwo(...pair);
  pair = pair.slice(0, 1);

  const rows = [['a', 1], ['b', 2]];
  for (const [s, _n] of rows) expectStr(s);
  rows[0].push(3);
}
