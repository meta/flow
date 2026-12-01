declare module "node:buffer" {
  interface Local {
    local: number;
  }
  // A `global` block declares globals, which can refer to the module's
  // declarations
  global {
    type BufferEncoding = "utf8" | "hex";
    interface UsesLocal extends Local {}
    namespace NodeJS {
      interface Foo {
        x: number;
      }
    }
    var globalValue: BufferEncoding;
  }
  export function f(): BufferEncoding;
}

declare module "other" {
  global {
    namespace NodeJS {
      interface Foo {
        y: string;
      }
    }
  }
}
