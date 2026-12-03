declare module "emitter-like" {
  class Emitter {
    on(name: string): this;
    emit(name: string): boolean;
  }
  class Good implements Emitter {
    on(name: string): this;
    emit(name: string): boolean;
  }
  class Bad implements Emitter { // ERROR
    on(name: string): this;
  }
  class Base {
    base(): void;
  }
  class Derived extends Base {
    derived(): void;
  }
  // The members of the class's supers are checked too
  class ImplementsDerived implements Derived { // ERROR
    derived(): void;
  }
  export { Emitter, Good, Bad, Derived, ImplementsDerived };
}
