// Consequences of giving template literals literal-like precision.

import * as React from 'react';

declare const s: string;
declare const n: number;

// Computed keys whose template types differ
function computed_keys() {
  const k1 = `First (${s})`;
  const k2 = `Second (${s})`;
  ({[k1]: 1, [k2]: 2}); // okay: disjoint templates merge into a string dict
  ({[`a_${n}`]: false, [`b_${n}`]: 'x'}); // error string ~> boolean (values still conflict)
  ({[`a_${n}`]: 1, [`a_${n}`]: 2}); // okay: same template shape
  ({[s]: 1, [n]: 2}); // error number ~> string (non-string-like keys stay strict)
}

// Disjoint template keys under a string indexer annotation
function computed_keys_annotated(index: number): {[key: string]: string} {
  return {
    [`token_name_${index}`]: '',
    [`ios_font_family_${index}`]: '',
    [`ios_font_weight_${index}`]: '',
  }; // okay
}

// A template key next to widened keys in an object with an indexer
function computed_keys_indexer() {
  const SHAPE = Object.freeze({LINK: 'link', NODE: 'node'});
  const o: {[key: string]: {...}} = {
    [SHAPE.LINK as string]: {},
    [`${SHAPE.LINK}:hover`]: {},
    [SHAPE.NODE as string]: {}, // TODO error indexer may overwrite explicit keys
  };
}

// Comparing a template to a literal it can't produce
function compare() {
  const key = `${n}:${n}`;
  if (key === '') {} // error
}

// Assigning templates to an annotated variable narrows it
function array_push() {
  let lines: Array<string> = [];
  lines = [`Processed: ${s}`, `Updated: ${s}`];
  lines.push(''); // TODO error '' ~> `Processed: ${string}` | `Updated: ${string}`
}

// Indexing with a template that the object's keys don't cover
function index_with_template() {
  const SIZES = {size48: 30, size64: 41};
  SIZES[`size${n}`]; // error
  declare const metrics: Partial<{views_7d: number, views_28d: number}>;
  declare const period: '7d' | '28d';
  metrics[`views_${period}`]; // okay
  metrics[`favorited_${period}`]; // error property missing
}

// A template resolves like a general-string intrinsic, since both `string`
// and string literals are accepted as components
function jsx_tag() {
  const Tag = `h${n}`;
  <Tag />; // okay
  ({}) as React.ComponentProps<typeof Tag>; // okay
}

// Folded union keys merge into a string dict instead of failing pairwise
function folded_union_keys(prefix: 'original' | 'updated'): {[key: string]: string} {
  return {
    [`${prefix}_hash`]: 'x',
    [`${prefix}_url`]: 'y',
  }; // okay
}

// Plain literal-union keys merge the same way
function literal_union_keys(k1: 'a' | 'b', k2: 'c' | 'd'): {[key: string]: string} {
  return {
    [k1]: 'x',
    [k2]: 'y',
  }; // okay
}

// ...but conflicting values still error
function union_keys_value_conflict(
  prefix: 'original' | 'updated',
): {[key: string]: string} {
  return {
    [`${prefix}_hash`]: 'x',
    [`${prefix}_url`]: 42, // error number ~> string
  };
}

// Multi-indexer template-literal spreads union overlapping indexers instead of intersecting or dropping them
function multi_tpl_indexer_spread(
  o_tpl: {[k: `foo_${number}`]: number, [k: `bar_${number}`]: boolean},
  k_tpl: 'foo_1' | 'other',
  m: {[k: `data-${number}`]: number, [k: string]: string},
  k_multi: 'data-1' | 'other',
): void {
  const x_tpl = {...o_tpl, [k_tpl]: 'str'};
  if (x_tpl.foo_1 !== undefined && typeof x_tpl.foo_1 !== 'string') {
    const b: boolean = x_tpl.foo_1; // error: number | boolean ~> boolean
  }
  const x_multi = {...m, [k_multi]: true};
  const bad_multi: string | boolean | void = x_multi['data-1']; // error: number ~> string | boolean | void
}

// Relational comparison accepts templates wherever strings are accepted,
// including unions that do not normalize
function ordered_comparison(
  min: string,
  u: `${number}-01-01` | string,
  cond: boolean,
): void {
  let start = '';
  if (cond) {
    start = `${n}-01-01`;
  } else {
    start = min;
  }
  if (min < start) {} // okay
  if (s < u) {} // okay
  if (s < 5) {} // error string ~> number
}

// A template over a mixed general+literal union still matches literals
// producible through either side (cf. MetaCRMGuidanceHomeUtils)
function mixed_union_placeholder(x: number | 1, y: string | 'a') {
  if (`H${x}` !== 'H1') {} // okay: 'H1' matches via x = 1
  if (`H${x}` !== 'Hx') {} // error: neither number text nor '1' is 'x'
  if (`H${y}` !== 'Ha') {} // okay
}

// `===` against a literal refines a template when the literal matches
function literal_refinement(a: string, b: string) {
  const k = `${a}_${b}`;
  if (k === 'www_www') {
    (k as 'www_www'); // okay
  }
  if (k !== 'www_www' && k !== 'distillery_distillery') {
    return;
  }
  if (k === 'distillery_distillery') {} // okay
}

// Component props (ReactDRO EvalT) and indirected EvalT placeholders concretize
// when folding value templates and subtyping templates against unions/wide strings.
function concretized_template_placeholders() {
  type Props = {type: 'modal' | 'media', name: string, id: number};
  type EventMap = {
    open_modal: (x: number) => void,
    open_media: (x: number) => void,
  };
  declare function listen<N extends keyof EventMap>(
    ev: N,
    cb: EventMap[N],
  ): void;

  component ModalWrapper(...props: Props) {
    const {type, name, id} = props;
    const ev: 'open_modal' | 'open_media' = `open_${type}`; // okay
    const badEv: 'open_modal' = `open_${type}`; // error
    listen(`open_${type}`, (x: number) => {}); // okay
    const wide: `hi_${string}` = `hi_${name}_${id}`; // okay
    return [ev, badEv, wide];
  }
  ModalWrapper;

  type IndirectUnion = `open_${Readonly<Props>['type']}`;
  declare const indirectUnion: IndirectUnion;
  indirectUnion as 'open_modal' | 'open_media'; // okay
  indirectUnion as 'open_modal'; // error

  type IndirectWide = `hi_${Readonly<Props>['name']}_${Readonly<Props>['id']}`;
  declare const indirectWide: IndirectWide;
  indirectWide as `hi_${string}`; // okay
  indirectWide as `bye_${string}`; // error

  // Literal precision preserved when TemplateLiteralT enumerates into a union
  declare function idEv<T extends 'open_modal' | 'open_media'>(x: T): T;
  function keepPrecision<K extends 'modal' | 'media'>(
    k: K,
  ): 'open_modal' | 'open_media' {
    return idEv(`open_${k}`); // okay
  }
  keepPrecision;

  // Generic with EvalT bound, nested template, RHS EvalT, and walk.rs inference
  type Meta = {kind: 'a' | 'b', num: number, str: string, suf: 'px', sep: '__'};
  function indirectGeneric<K extends Meta['kind'], N extends Meta['num']>(
    k: K,
    n: N,
  ): ['p_a' | 'p_b', `a_${Meta['str']}`, `${string}${Meta['suf']}`] {
    return [`p_${k}`, `a_b_${n}`, `a_${n}px`]; // okay
  }
  indirectGeneric;

  type NestedInner = `b_${Meta['kind']}`;
  declare const nested: `a_${NestedInner}`;
  nested as 'a_b_a' | 'a_b_b'; // okay

  declare function parseWithSep<T>(x: `a${Meta['sep']}${T}`): T;
  parseWithSep('a__hello') as 'hello'; // okay
}
