// In a Flow file, a namespace doesn't merge with another
declare namespace N {
  declare const a: number;
}
declare namespace N { // ERROR
  declare const b: string;
}
