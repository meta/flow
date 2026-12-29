type Item = {p: ?number};

function keyNeverReassigned(o: {[key: string]: Item}, k: string) {
  o[k].p = 42;
  o[k].p as number; // ok
}

function keyChangedInRhs(o: {[key: string]: Item}) {
  let k = 'a';
  o[k].p = ((k = 'b'), 42);
  o[k].p as number; // error: reads o.b.p
}

function keyChangedAfter(o: {[key: string]: Item}) {
  let k = 'a';
  o[k].p = 42;
  k = 'b';
  o[k].p as number; // error: reads o.b.p
}

function staticKey(o: {[key: string]: Item}) {
  o['a'].p = 42;
  o['a'].p as number; // ok
}
