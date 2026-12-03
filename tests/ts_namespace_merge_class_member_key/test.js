import { Emitter } from "emitter";
import { Emitter as LocalEmitter } from "./exporter";

class Sub extends Emitter {
  foo(): void {}
}
new Sub().on("x").foo();
new Sub().on("x").bar(); // ERROR
new Sub()[Emitter.handler]?.(new Error());
new Sub()[Emitter.handler]?.(""); // ERROR

class LocalSub extends LocalEmitter {
  foo(): void {}
}
new LocalSub().on("x").foo();
new LocalSub().on("x").bar(); // ERROR
new LocalSub()[LocalEmitter.handler]?.(new Error());
new LocalSub()[LocalEmitter.handler]?.(""); // ERROR
