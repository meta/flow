type A = {[[call]](x: string): void};
type B = {[[foo]]: string};
declare class C {
  static [[call]](): void;
}
type D = {(x: string): void};
