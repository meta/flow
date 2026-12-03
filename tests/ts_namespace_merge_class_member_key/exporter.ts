declare class Emitter {
  constructor();
}
interface Emitter {
  [Emitter.handler]?(error: Error): void;
  on(name: string): this;
}
declare namespace Emitter {
  const handler: unique symbol;
}
export { Emitter };
