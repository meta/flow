declare module "http" {
  // Like TypeScript, an ambient class can be referenced before its declaration
  interface ServerOptions<
    Request extends typeof IncomingMessage = typeof IncomingMessage,
  > {
    request: Request;
  }
  class IncomingMessage {
    method(): string;
  }
  class Agent extends BaseAgent {}
  class BaseAgent {
    destroy(): void;
  }
  namespace Nested {
    const message: typeof Later;
    class Later {
      later(): number;
    }
  }

  // and merges with the interfaces of the same name
  interface Emitter {
    on(): this;
  }
  class Socket {
    write(data: string): boolean;
  }
  interface Socket extends Emitter {
    end(): void;
  }
}

declare module "net" {
  export class Server {
    close(): void;
  }
  export interface Server {
    listen(port: number): void;
  }
}
