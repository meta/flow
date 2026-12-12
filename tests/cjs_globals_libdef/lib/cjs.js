declare var global: typeof globalThis;
declare var exports: {
  handler: (req: number) => void,
  ...
};
declare var module: {
  exports: {
    handler: (req: number) => void,
    ...
  },
  id: string,
  ...
};
declare var require: {
  (id: string): any,
  resolve(id: string): string,
  ...
};
