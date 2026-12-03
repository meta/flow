declare namespace Runtime {
  interface RefCounted {
    ref(): this;
    unref(): this;
  }
}

declare class Emitter<T = string> {
  on(event: T): this;
}
