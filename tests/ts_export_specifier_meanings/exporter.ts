export { Point, Late };

interface Point {
  x: number;
}
declare const Point: {
  new (x: number): Point;
};
type Late = string;
