declare module "emitter" {
  class Emitter {
    constructor();
  }
  interface Emitter {
    [Emitter.handler]?(error: Error): void;
    on(name: string): this;
  }
  namespace Emitter {
    const handler: unique symbol;
  }
  export { Emitter };
}
