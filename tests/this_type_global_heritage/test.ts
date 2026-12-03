// A heritage clause that names a global class-like, or a member of a global namespace, binds the
// derived type's `this`, as it does for a local or imported one.

interface Timer extends Runtime.RefCounted {
  ref(): this;
  unref(): this;
}

interface Stream extends Emitter<string> {
  on(event: string): this;
}

interface DefaultStream extends Emitter {
  on(event: string): this;
}

interface WrongTimer extends Runtime.RefCounted {
  ref(): number; // ERROR
}

export {};
