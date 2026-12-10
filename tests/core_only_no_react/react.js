declare opaque type Server<out T> super T extends T;

declare module 'react' {
  declare export hook useState<S>(initial: S): Server<[S, (value: S) => void]>;
}
