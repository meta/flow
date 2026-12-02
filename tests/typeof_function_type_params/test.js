// @flow

import {
  TextNodeLike,
  patchStyle,
  prop,
  unbox,
  shadow,
  optional,
  Builder,
  Bodyless,
  err,
  noCapture,
} from './lib';
import type {Handler, Box} from './lib';

declare const node: TextNodeLike;
patchStyle(node, {
  color: (current, target) => {
    target as TextNodeLike; // ok
    target as string; // error
    return '';
  },
});

declare const h: Handler<number>;
h(1, 2); // ok
h(1, 'a'); // error

prop({v: 1}, 2) as number; // ok
prop({v: 1}, 'a') as number; // error
declare const b: Box<string>;
unbox(b, '') as string; // ok
unbox(b, 1) as string; // error

shadow(1, (x, y) => {
  y as string; // ok
  y as number; // error
}) as number; // ok

optional(1, undefined); // ok
optional(1, 'a'); // error

declare const builder: Builder;
builder.set(builder, b2 => {
  b2 as Builder; // ok
}) as Builder; // ok

declare const bodyless: Bodyless;
bodyless.m(1) as number; // ok
bodyless.m(1) as string; // error

err('') as Error; // ok
err('') as string; // error

noCapture(1, <T>(y: T, z: number): T => y); // ok
