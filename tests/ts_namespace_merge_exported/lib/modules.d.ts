declare module "exported" {
  export function format(x: unknown): string;
  export namespace format {
    const custom: unique symbol;
  }
  export interface Formattable {
    [format.custom](): string;
  }
  export class Pool {
    constructor();
  }
  export namespace Pool {
    const size: number;
  }
  export type Size = typeof Pool.size;
}
