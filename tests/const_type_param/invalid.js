interface I1<const T> { x: T } // error, modifier cannot appear here
type T<const X> = X; // error, modifier cannot appear here
