// Reduced from `@vue/test-utils` in cypress's `vue/dist/index.d.ts`. `Options`, `Instance` and
// `Public` come from a module that does not resolve, so they are `any`, and so is each application
// of them. Checking that `Base` implements `Like` compares the overloads of `find` through `Omit`
// of its subclasses, solving the type parameters of one overload of `find` against another.

// $FlowFixMe[cannot-resolve-module]
import {Options, Instance, Public} from 'unresolved';

declare class El {}
declare class Sub extends El {}

interface Like {
  get<T extends Sub = Sub>(selector: string): Omit<Wrapper<T>, 'exists'>;
  get<T extends El = El>(selector: string): Omit<Wrapper<T>, 'exists'>;
}

declare abstract class Base<E extends El> implements Like {
  find<P, R, D>(o: Options<P, R, D>): Vue<Instance<P, R, D>>;
  find<T extends Options>(selector: string): Vue<T extends Options<infer P> ? Instance<P> : Instance>;
  get<T extends Sub = Sub>(selector: string): Omit<Wrapper<T>, 'exists'>;
}

declare class Wrapper<N extends El> extends Base<N> {}
declare class Vue<VM = unknown, T extends Public = VM & Public> extends Base<El> {}
