import * as React from 'react';

declare component P1(a1: number);
declare component P2(a2: number);
declare component P3(a3: number);
declare component P4(a4: number);
declare component P5(a5: number);
declare component P6(a6: number);
declare component P7(a7: number);
declare component P8(a8: number);
declare component P9(a9: number);
declare component P10(a10: number);
declare component P11(a11: number);
declare component P12(a12: number);
declare component P13(a13: number);
declare component P14(a14: number);
declare component P15(a15: number);
declare component P16(a16: number);
declare component P17(a17: number);
declare component P18(a18: number);
declare component P19(a19: number);
declare component P20(a20: number);
declare component P21(a21: number);
declare component P22(a22: number);
declare component P23(a23: number);
declare component P24(a24: number);
declare component P25(a25: number);
declare component P26(a26: number);

// 26 sibling React.PropsOf spreads inside Omit/Readonly
type Props26 = Readonly<{
  ...Omit<
    {
      ...React.PropsOf<P1>,
      ...React.PropsOf<P2>,
      ...React.PropsOf<P3>,
      ...React.PropsOf<P4>,
      ...React.PropsOf<P5>,
      ...React.PropsOf<P6>,
      ...React.PropsOf<P7>,
      ...React.PropsOf<P8>,
      ...React.PropsOf<P9>,
      ...React.PropsOf<P10>,
      ...React.PropsOf<P11>,
      ...React.PropsOf<P12>,
      ...React.PropsOf<P13>,
      ...React.PropsOf<P14>,
      ...React.PropsOf<P15>,
      ...React.PropsOf<P16>,
      ...React.PropsOf<P17>,
      ...React.PropsOf<P18>,
      ...React.PropsOf<P19>,
      ...React.PropsOf<P20>,
      ...React.PropsOf<P21>,
      ...React.PropsOf<P22>,
      ...React.PropsOf<P23>,
      ...React.PropsOf<P24>,
      ...React.PropsOf<P25>,
      ...React.PropsOf<P26>,
    },
    'a2',
  >,
  extra: string,
}>;

declare const p26: Props26;
p26.a1 as number; // ok
p26.a26 as number; // ok
p26.extra as string; // ok
p26.a1 as string; // error: number ~> string

// 78 sibling React.PropsOf spreads (exceeds recursion_limit=500 on master)
type Props78 = {
  ...React.PropsOf<P1>,
  ...React.PropsOf<P2>,
  ...React.PropsOf<P3>,
  ...React.PropsOf<P4>,
  ...React.PropsOf<P5>,
  ...React.PropsOf<P6>,
  ...React.PropsOf<P7>,
  ...React.PropsOf<P8>,
  ...React.PropsOf<P9>,
  ...React.PropsOf<P10>,
  ...React.PropsOf<P11>,
  ...React.PropsOf<P12>,
  ...React.PropsOf<P13>,
  ...React.PropsOf<P14>,
  ...React.PropsOf<P15>,
  ...React.PropsOf<P16>,
  ...React.PropsOf<P17>,
  ...React.PropsOf<P18>,
  ...React.PropsOf<P19>,
  ...React.PropsOf<P20>,
  ...React.PropsOf<P21>,
  ...React.PropsOf<P22>,
  ...React.PropsOf<P23>,
  ...React.PropsOf<P24>,
  ...React.PropsOf<P25>,
  ...React.PropsOf<P26>,
  ...React.PropsOf<P1>,
  ...React.PropsOf<P2>,
  ...React.PropsOf<P3>,
  ...React.PropsOf<P4>,
  ...React.PropsOf<P5>,
  ...React.PropsOf<P6>,
  ...React.PropsOf<P7>,
  ...React.PropsOf<P8>,
  ...React.PropsOf<P9>,
  ...React.PropsOf<P10>,
  ...React.PropsOf<P11>,
  ...React.PropsOf<P12>,
  ...React.PropsOf<P13>,
  ...React.PropsOf<P14>,
  ...React.PropsOf<P15>,
  ...React.PropsOf<P16>,
  ...React.PropsOf<P17>,
  ...React.PropsOf<P18>,
  ...React.PropsOf<P19>,
  ...React.PropsOf<P20>,
  ...React.PropsOf<P21>,
  ...React.PropsOf<P22>,
  ...React.PropsOf<P23>,
  ...React.PropsOf<P24>,
  ...React.PropsOf<P25>,
  ...React.PropsOf<P26>,
  ...React.PropsOf<P1>,
  ...React.PropsOf<P2>,
  ...React.PropsOf<P3>,
  ...React.PropsOf<P4>,
  ...React.PropsOf<P5>,
  ...React.PropsOf<P6>,
  ...React.PropsOf<P7>,
  ...React.PropsOf<P8>,
  ...React.PropsOf<P9>,
  ...React.PropsOf<P10>,
  ...React.PropsOf<P11>,
  ...React.PropsOf<P12>,
  ...React.PropsOf<P13>,
  ...React.PropsOf<P14>,
  ...React.PropsOf<P15>,
  ...React.PropsOf<P16>,
  ...React.PropsOf<P17>,
  ...React.PropsOf<P18>,
  ...React.PropsOf<P19>,
  ...React.PropsOf<P20>,
  ...React.PropsOf<P21>,
  ...React.PropsOf<P22>,
  ...React.PropsOf<P23>,
  ...React.PropsOf<P24>,
  ...React.PropsOf<P25>,
  ...React.PropsOf<P26>,
};

declare const p78: Props78;
p78.a1 as number; // ok
p78.a26 as number; // ok
p78.a1 as string; // error: number ~> string

// Value object literal spread with 52 sibling React.PropsOf operands
declare const v1: React.PropsOf<P1>;
declare const v2: React.PropsOf<P2>;
const wideValue = {
  ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2,
  ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2,
  ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2,
  ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2,
  ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2, ...v1, ...v2,
  ...v1, ...v2,
};
wideValue.a1 as number; // ok
wideValue.a2 as number; // ok
wideValue.a1 as string; // error: number ~> string

// Cyclic object spreads still terminate with recursive-definition error
type Loop = {...Loop};
type LoopWithSibling = {...LoopWithSibling, ...React.PropsOf<P1>};

// Spread of a wide union of annotated evaluated object aliases (`Readonly<{...}>`)
// evaluates top-level `EvalT`s on `AnnotT` without extra `Resolve::List` depth.
type CommonCol<K> = Readonly<{key: K, sortable?: boolean}>;
type ColA<K> = Readonly<{...CommonCol<K>, kind: 'a'}>;
type ColB<K> = Readonly<{...CommonCol<K>, kind: 'b'}>;
type ColC<K> = Readonly<{...CommonCol<K>, kind: 'c'}>;
type ColD<K> = Readonly<{...CommonCol<K>, kind: 'd'}>;
type ColE<K> = Readonly<{...CommonCol<K>, kind: 'e'}>;
type ColF<K> = Readonly<{...CommonCol<K>, kind: 'f'}>;
type TableCol<K> = ColA<K> | ColB<K> | ColC<K> | ColD<K> | ColE<K> | ColF<K>;
declare function mkCol1(): TableCol<string>;
declare function mkCol2(): TableCol<string>;
declare function mkCol3(): TableCol<string>;
declare function mkCol4(): TableCol<string>;
declare function mkCol5(): TableCol<string>;
declare function mkCol6(): TableCol<string>;
declare function mkCol7(): TableCol<string>;
declare function mkCol8(): TableCol<string>;
declare function mkCol9(): TableCol<string>;
declare function mkCol10(): TableCol<string>;

function mapCols(fast: boolean): ReadonlyArray<TableCol<string>> {
  const baseCols = [
    mkCol1(), mkCol2(), mkCol3(), mkCol4(),
    mkCol5(), mkCol6(), mkCol7(), mkCol8(),
  ];
  const cols = fast
    ? [...baseCols, mkCol9()]
    : [...baseCols, mkCol10(), mkCol9()];
  return cols.map(col => ({...col, sortable: undefined})); // OK
}

// Large union-key indexed access on a ReactDRO-wrapped Record collapses
// duplicate evaluated EvalTs into a single ObjT before spread.
type BigKey =
  | 'a0' | 'a1' | 'a2' | 'a3' | 'a4' | 'a5' | 'a6' | 'a7' | 'a8' | 'a9' | 'A0' | 'A1' | 'A2' | 'A3' | 'A4' | 'A5' | 'A6' | 'A7' | 'A8' | 'A9'
  | 'b0' | 'b1' | 'b2' | 'b3' | 'b4' | 'b5' | 'b6' | 'b7' | 'b8' | 'b9' | 'B0' | 'B1' | 'B2' | 'B3' | 'B4' | 'B5' | 'B6' | 'B7' | 'B8' | 'B9'
  | 'c0' | 'c1' | 'c2' | 'c3' | 'c4' | 'c5' | 'c6' | 'c7' | 'c8' | 'c9' | 'C0' | 'C1' | 'C2' | 'C3' | 'C4' | 'C5' | 'C6' | 'C7' | 'C8' | 'C9'
  | 'd0' | 'd1' | 'd2' | 'd3' | 'd4' | 'd5' | 'd6' | 'd7' | 'd8' | 'd9' | 'D0' | 'D1' | 'D2' | 'D3' | 'D4' | 'D5' | 'D6' | 'D7' | 'D8' | 'D9'
  | 'e0' | 'e1' | 'e2' | 'e3' | 'e4' | 'e5' | 'e6' | 'e7' | 'e8' | 'e9' | 'E0' | 'E1' | 'E2' | 'E3' | 'E4' | 'E5' | 'E6' | 'E7' | 'E8' | 'E9'
  | 'f0' | 'f1' | 'f2' | 'f3' | 'f4' | 'f5' | 'f6' | 'f7' | 'f8' | 'f9' | 'F0' | 'F1' | 'F2' | 'F3' | 'F4' | 'F5' | 'F6' | 'F7' | 'F8' | 'F9'
  | 'g0' | 'g1' | 'g2' | 'g3' | 'g4' | 'g5' | 'g6' | 'g7' | 'g8' | 'g9' | 'G0' | 'G1' | 'G2' | 'G3' | 'G4' | 'G5' | 'G6' | 'G7' | 'G8' | 'G9'
  | 'h0' | 'h1' | 'h2' | 'h3' | 'h4' | 'h5' | 'h6' | 'h7' | 'h8' | 'h9' | 'H0' | 'H1' | 'H2' | 'H3' | 'H4' | 'H5' | 'H6' | 'H7' | 'H8' | 'H9'
  | 'i0' | 'i1' | 'i2' | 'i3' | 'i4' | 'i5' | 'i6' | 'i7' | 'i8' | 'i9' | 'I0' | 'I1' | 'I2' | 'I3' | 'I4' | 'I5' | 'I6' | 'I7' | 'I8' | 'I9'
  | 'j0' | 'j1' | 'j2' | 'j3' | 'j4' | 'j5' | 'j6' | 'j7' | 'j8' | 'j9' | 'J0' | 'J1' | 'J2' | 'J3' | 'J4' | 'J5' | 'J6' | 'J7' | 'J8' | 'J9'
  | 'k0' | 'k1' | 'k2' | 'k3' | 'k4' | 'k5' | 'k6' | 'k7' | 'k8' | 'k9' | 'K0' | 'K1' | 'K2' | 'K3' | 'K4' | 'K5' | 'K6' | 'K7' | 'K8' | 'K9'
  | 'l0' | 'l1' | 'l2' | 'l3' | 'l4' | 'l5' | 'l6' | 'l7' | 'l8' | 'l9' | 'L0' | 'L1' | 'L2' | 'L3' | 'L4' | 'L5' | 'L6' | 'L7' | 'L8' | 'L9'
  | 'm0' | 'm1' | 'm2' | 'm3' | 'm4' | 'm5' | 'm6' | 'm7' | 'm8' | 'm9' | 'M0' | 'M1' | 'M2' | 'M3' | 'M4' | 'M5' | 'M6' | 'M7' | 'M8' | 'M9'
  | 'n0' | 'n1' | 'n2' | 'n3' | 'n4' | 'n5' | 'n6' | 'n7' | 'n8' | 'n9' | 'N0' | 'N1' | 'N2' | 'N3' | 'N4' | 'N5' | 'N6' | 'N7' | 'N8' | 'N9'
  | 'o0' | 'o1' | 'o2' | 'o3' | 'o4' | 'o5' | 'o6' | 'o7' | 'o8' | 'o9' | 'O0' | 'O1' | 'O2' | 'O3' | 'O4' | 'O5' | 'O6' | 'O7' | 'O8' | 'O9'
  | 'p0' | 'p1' | 'p2' | 'p3' | 'p4' | 'p5' | 'p6' | 'p7' | 'p8' | 'p9' | 'P0' | 'P1' | 'P2' | 'P3' | 'P4' | 'P5' | 'P6' | 'P7' | 'P8' | 'P9'
  | 'q0' | 'q1' | 'q2' | 'q3' | 'q4' | 'q5' | 'q6' | 'q7' | 'q8' | 'q9' | 'Q0' | 'Q1' | 'Q2' | 'Q3' | 'Q4' | 'Q5' | 'Q6' | 'Q7' | 'Q8' | 'Q9'
  | 'r0' | 'r1' | 'r2' | 'r3' | 'r4' | 'r5' | 'r6' | 'r7' | 'r8' | 'r9' | 'R0' | 'R1' | 'R2' | 'R3' | 'R4' | 'R5' | 'R6' | 'R7' | 'R8' | 'R9'
  | 's0' | 's1' | 's2' | 's3' | 's4' | 's5' | 's6' | 's7' | 's8' | 's9' | 'S0' | 'S1' | 'S2' | 'S3' | 'S4' | 'S5' | 'S6' | 'S7' | 'S8' | 'S9'
  | 't0' | 't1' | 't2' | 't3' | 't4' | 't5' | 't6' | 't7' | 't8' | 't9' | 'T0' | 'T1' | 'T2' | 'T3' | 'T4' | 'T5' | 'T6' | 'T7' | 'T8' | 'T9'
  | 'u0' | 'u1' | 'u2' | 'u3' | 'u4' | 'u5' | 'u6' | 'u7' | 'u8' | 'u9' | 'U0' | 'U1' | 'U2' | 'U3' | 'U4' | 'U5' | 'U6' | 'U7' | 'U8' | 'U9'
  | 'v0' | 'v1' | 'v2' | 'v3' | 'v4' | 'v5' | 'v6' | 'v7' | 'v8' | 'v9' | 'V0' | 'V1' | 'V2' | 'V3' | 'V4' | 'V5' | 'V6' | 'V7' | 'V8' | 'V9'
  | 'w0' | 'w1' | 'w2' | 'w3' | 'w4' | 'w5' | 'w6' | 'w7' | 'w8' | 'w9' | 'W0' | 'W1' | 'W2' | 'W3' | 'W4' | 'W5' | 'W6' | 'W7' | 'W8' | 'W9'
  | 'x0' | 'x1' | 'x2' | 'x3' | 'x4' | 'x5' | 'x6' | 'x7' | 'x8' | 'x9' | 'X0' | 'X1' | 'X2' | 'X3' | 'X4' | 'X5' | 'X6' | 'X7' | 'X8' | 'X9'
  | 'y0' | 'y1' | 'y2' | 'y3' | 'y4' | 'y5' | 'y6' | 'y7' | 'y8' | 'y9' | 'Y0' | 'Y1' | 'Y2' | 'Y3' | 'Y4' | 'Y5' | 'Y6' | 'Y7' | 'Y8' | 'Y9'
  | 'z0' | 'z1' | 'z2' | 'z3' | 'z4' | 'z5' | 'z6' | 'z7' | 'z8' | 'z9' | 'Z0' | 'Z1' | 'Z2' | 'Z3' | 'Z4' | 'Z5' | 'Z6' | 'Z7' | 'Z8' | 'Z9';
declare hook useBigConfig(): {schema: Record<BigKey, {[key: string]: {id: string}}>};

component BigRecordSpread(k: BigKey) {
  const {schema} = useBigConfig();
  const base: {[key: string]: {id: string}} = {};
  const merged = {...base, ...schema[k]}; // OK: no RecursionLimitError
  merged as {[key: string]: {id: string}}; // OK
  return null;
}
