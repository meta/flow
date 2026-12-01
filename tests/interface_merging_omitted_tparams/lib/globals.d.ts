// Like TypeScript, a declaration can leave out the trailing type parameters
// that have defaults
interface DefaultedFirst<T = string> {
  a: T;
}
interface DefaultedFirst {
  b: number;
}

interface MonoFirst {
  b: number;
}
interface MonoFirst<T = string> {
  a: T;
}

interface Partial2<A, B = number> {
  a: A;
  b: B;
}
interface Partial2<A> {
  c: A;
}

interface ShorterFirst<A> {
  c: A;
}
interface ShorterFirst<A, B = number> {
  a: A;
  b: B;
}

interface MissingDefault<A> {} // ERROR
interface MissingDefault<A, B> {}
