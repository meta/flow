declare module "node:base" {
  function f(): number;
  const c: string;
  interface I {
    i: number;
  }
  class K {
    k(): boolean;
  }
}

declare module "base" {
  export * from "node:base";
}

declare module "star-as" {
  export * as base from "node:base";
}

declare module "named-from" {
  export { f, c as renamed, type I } from "node:base";
}

declare module "local" {
  function g(): boolean;
  const notExported: string;
  export { g, g as h };
}
