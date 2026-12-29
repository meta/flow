type Wrap<T> = {v: {...T}};
type Finite = Wrap<Wrap<Wrap<Wrap<{a: number}>>>>;
declare export var nested: {left: Finite, right: {sibling: Finite}};
