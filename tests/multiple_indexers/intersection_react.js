import * as React from 'react';
import type {
  InterA,
  InterB,
  OverlapSelf,
  PartialL,
  PartialR,
  ReactConfigMulti,
  ReactDefaultsMulti,
  ReactExpectedBad,
  ReactExpectedOK,
  SibAB,
  SibBA,
} from './intersection_defs';

// Slice intersection preserves and merges multiple indexers
{
  declare const ab: {...(InterA & InterB)};
  ab[0].a as number; // OK
  ab[0].c as boolean; // OK
  ab['foo'].b as string; // OK
  ab['foo'].d as number; // OK
  ab[0].c as string; // ERROR: boolean ~> string

  // Partial overlap across incomparable keys
  declare const partial: {...(PartialL & PartialR)};
  declare const partialSym: symbol;
  partial[partialSym].x as boolean; // OK
  partial[partialSym].b as string; // OK
  partial['c'].a as number; // OK
  partial['c'].b as string; // OK
  partial['a']; // ERROR: property `a` missing

  // Idempotence: A & A does not synthesize duplicate overlapping indexers
  declare const selfArr: Array<{...(OverlapSelf & OverlapSelf)}>;
  selfArr as Array<OverlapSelf>; // OK
}

// Multiple interface inheritance intersects overlapping indexers via ObjectKitInheritance
{
  declare const ab: {...SibAB};
  declare const ba: {...SibBA};
  ab['foo'].a as number; // OK
  ab['foo'].b as string; // OK
  ba['foo'].a as number; // OK
  ba['foo'].b as string; // OK
  ab['foo'].a as string; // ERROR: number ~> string
}

// React config merging preserves multiple indexers and unions overlapping defaults
{
  class CompOK extends React.Component<ReactExpectedOK> {
    static defaultProps: ReactDefaultsMulti = ({} as any);
  }
  class CompBad extends React.Component<ReactExpectedBad> {
    static defaultProps: ReactDefaultsMulti = ({} as any);
  }
  declare const cfg: ReactConfigMulti;
  <CompOK {...cfg} />; // OK: config + defaultProps merge into ReactExpectedOK
  <CompBad {...cfg} />; // ERROR: number from defaultProps [index: number] ~> string
}
