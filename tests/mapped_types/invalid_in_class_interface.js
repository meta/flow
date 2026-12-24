// No mapped types in declared classes or interfaces
type O = {foo: number};
declare class DeclaredClass {
  [x in keyof O]: number; // ERROR
}
interface I {
  [x in keyof O]: number; // ERROR
}
