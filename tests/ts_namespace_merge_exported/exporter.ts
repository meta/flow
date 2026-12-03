export declare function format(x: unknown): string;
export declare namespace format {
  const custom: unique symbol;
}
export interface Formattable {
  [format.custom](): string;
}
export declare class Pool {
  constructor();
}
export declare namespace Pool {
  const size: number;
}
export type Size = typeof Pool.size;
