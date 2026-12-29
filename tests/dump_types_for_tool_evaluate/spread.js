declare opaque type Box<out T> super T extends T;
type Base = {readonly x?: string};
declare const value: Box<{...Base, readonly y: number}>;
value;
