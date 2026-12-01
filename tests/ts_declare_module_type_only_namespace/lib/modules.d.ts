declare module "node:inspector" {
  // A namespace with only types is a type export of the module
  namespace Runtime {
    interface Created {
      id: number;
    }
  }
}

declare module "inspector" {
  export * from "node:inspector";
}

declare module "node:inspector/promises" {
  import { Runtime } from "inspector";
  function created(): Runtime.Created;
}
