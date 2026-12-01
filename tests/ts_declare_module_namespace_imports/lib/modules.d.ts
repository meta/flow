declare module "base" {
  class Base {
    base(): number;
  }
  interface BaseShape {
    shape: string;
  }
  function make(): Base;
}

declare module "derived" {
  import { Base, BaseShape } from "base";
  namespace Derived {
    // A namespace nested in a `declare module` reads the module's imports and
    // `import()` types as library modules
    interface FromClass extends Base {}
    interface FromInterface extends BaseShape {}
    type BaseModule = typeof import("base");
    namespace Nested {
      interface FromNested extends Base {}
    }
    const value: number;
  }
  export = Derived;
}
