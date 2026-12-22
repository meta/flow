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
