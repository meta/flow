// @flow

declare var module: {
  exports: any,
  id: string,
  ...
};
declare var require: {
  (id: string): any,
  main: typeof module,
  ...
};
declare var exports: {writeonly [key: string]: unknown};

{
  exports.foo = 5;
}
