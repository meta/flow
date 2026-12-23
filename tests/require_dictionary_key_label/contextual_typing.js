declare var arr: Array<{data: ?{[key: string]: string}}>;
type S = string;

// The label error does not keep the annotation from typing `item`.
function f(): Array<{[S]: string}> { // error
  return arr.map(item => item.data ?? {}); // ok
}
