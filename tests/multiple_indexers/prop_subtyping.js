import type {
  NumStr,
  OverlapIncompRO,
} from './subtyping_defs';

// Object property subtyping against multiple indexers (both lower props -> upper
// multi-indexers and lower multi-indexers -> upper props).
{
  declare const numStr: NumStr;
  numStr as {0: number, foo: string, ...}; // OK: '0' routes to [number], 'foo' to [string]
  numStr as {readonly 0?: number, readonly foo?: string, ...}; // OK

  const obj: NumStr = {0: 1, foo: 'a'}; // OK: '0' checked against [number], 'foo' against [string]
  obj;

  declare const overlap: OverlapIncompRO;
  overlap as {
    readonly a: {a: number, ...},
    readonly b: {a: number, b: string, ...},
    readonly c: {b: string, ...},
    ...
  }; // OK: 'b' combines both incomparable indexers
}
