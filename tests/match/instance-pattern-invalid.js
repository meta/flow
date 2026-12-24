declare class Point {
  x: number;
}
declare const x: Point;

match (x) {
  Point {x, ...} => {} // ERROR
}
