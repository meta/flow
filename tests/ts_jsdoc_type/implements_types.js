// @flow

export interface Runnable {
  run(input: string): number;
}

export interface Named {
  name: string;
}

export interface BoxIface<T> {
  value: T;
}
