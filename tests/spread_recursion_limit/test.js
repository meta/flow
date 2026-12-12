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
