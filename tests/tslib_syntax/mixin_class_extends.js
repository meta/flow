// Mixin class extends - still an error
declare function Mixin<T>(base: T): T;
declare class Base {}
class MixinTest extends Mixin(Base) {} // ERROR
declare class DeclMixinTest extends Mixin(Base) {} // ERROR
