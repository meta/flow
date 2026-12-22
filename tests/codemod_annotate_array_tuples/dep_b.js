// @flow

export type Bar = {tag: string};
export type Baz = {count: number};
export function makeBaz(): Baz {
  return {count: 2};
}
