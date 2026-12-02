declare module "buffer-like" {
  // Like TypeScript, the export names every meaning of `Buf`, which is declared
  // after it: the interface in a type position and the var in a value position
  export { Buf };
  global {
    type Encoding = "ascii" | "utf8";
    namespace Encodings {
      // A global that is only a type is exported as a type
      export { Encoding };
    }
    interface BufConstructor {
      from(s: string): Buf;
    }
    interface Buf {
      length: number;
    }
    var Buf: BufConstructor;
  }
  function concat(bufs: Array<Buf>): Buf;
  export { concat };
}

interface Shadowed {
  s: string;
}

declare module "shadowed" {
  // The value hides the global type, so it is the only meaning exported
  const Shadowed: number;
  export { Shadowed };
}

declare namespace Shadowing {
  const Shadowed: number;
  namespace Exported {
    export { Shadowed };
  }
}

declare namespace Shapes {
  interface Square {
    side: number;
  }
  var Square: {
    new (side: number): Square;
  };
  type Circle = { radius: number };
  namespace Exported {
    export { Square, Circle };
  }
}
