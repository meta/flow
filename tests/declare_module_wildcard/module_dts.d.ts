export const something: number;

declare module '*.in-module-dts' { // ERROR: non-libdef declare module
  export const nope: number;
}
