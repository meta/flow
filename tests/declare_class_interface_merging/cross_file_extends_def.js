interface Named {
  name: string;
}
interface Sized<T> {
  size(): T;
}

declare class F {
  x: number;
}
interface F extends Named, Sized<number> {}

interface G<T> extends Sized<T> {}
declare class G<T> {
  x: T;
}

declare export {F, G};
