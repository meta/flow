// @flow

function add(a: number, b: number): number {
  return a + b;
}

const ok: number = add(1, 2);
const bad: string = add(1, 2); // error: number ~> string

enum Color of string {
  Red = 'red',
  Green = 'green',
}

const c: Color = Color.Red;
const badColor: Color = 'red'; // error: string ~> Color

component Greeting(name: string) {
  return name;
}

const el = <Greeting name="world" />;
const badEl = <Greeting name={123} />; // error: number ~> string

const matched: string = match (c) {
  Color.Red => 'r',
  Color.Green => 'g',
};

function pair<A, B>(a: A, b: B): [A, B] {
  return [a, b];
}
const okPair: [number, string] = pair<_, string>(1, 'a');
const badPair: [string, string] = pair<_, string>(1, 'a'); // error: number ~> string

class Box<A, B> {
  a: A;
  b: B;
  constructor(a: A, b: B) {
    this.a = a;
    this.b = b;
  }
}
const okBox: Box<number, string> = new Box<_, string>(1, 'a');
const badBox: Box<string, string> = new Box<_, string>(1, 'a'); // error: number ~> string

function takesDir(dir: 'up' | 'down'): void {}
takesDir(`down`); // ok: no-substitution template literal keeps call-arg hint

let _;
const okUninit: [number, string] = pair<_, string>(1, 'a'); // ok: `_` does not read `let _`
