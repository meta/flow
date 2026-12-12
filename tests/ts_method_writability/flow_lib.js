// @flow

export interface FlowI {
  m(x: number): void;
}

export type FlowObj = {
  m(x: number): void,
};

export class FlowClass {
  m(x: number): void {}
  static sm(x: number): void {}
}

export const flowObjLit = {
  m(x: number): void {},
};
