// A class whose superclass is an application of `Class<any>` meets other instances through that
// `any`, as in subtyping.
declare const AnyParent: Class<any>;
declare class Base extends AnyParent {}
declare class Child extends Base {}
declare const child: Child;

declare function unwrap<T>(p: Promise<T>): T;
const unwrapped = unwrap(child); // error
unwrapped as empty;

async function f() {
  const awaited = await child;
  awaited as empty;
}
