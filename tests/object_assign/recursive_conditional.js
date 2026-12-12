type Loop<X> = X extends number ? Loop<X> : {q: 1};
declare const loop: Loop<number>; // error: recursion limit
Object.assign({}, loop);
