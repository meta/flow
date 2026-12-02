declare module "merged" {
  class C {
    constructor();
  }
  namespace C {
    const label: string;
  }
  function f(): void;
  namespace f {
    let count: number;
  }
  type Label = typeof C.label;
  type Count = typeof f.count;
  export { C, f, Label, Count };
}

declare module "keyed" {
  const key: unique symbol;
  interface Keyed {
    [key](): string;
  }
  export { key, Keyed };
}

declare namespace Outer {
  class C {
    constructor();
  }
  namespace C {
    const label: string;
  }
  type Label = typeof C.label;
}
