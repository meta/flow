function increment_string_index(text: string): null | number {
  let i = 0;
  if (text[i] !== '=') {
    return null;
  }
  i++;
  if (text[i] !== '"') {
    return null;
  } // ok
  return i;
}

function assign_string_index(text: string): null | number {
  let i = 0;
  if (text[i] !== '=') {
    return null;
  }
  i = i + 1;
  if (text[i] !== '"') {
    return null;
  } // ok
  return i;
}

function compound_assign_string_index(text: string): null | number {
  let i = 0;
  if (text[i] !== '=') {
    return null;
  }
  i += 1;
  if (text[i] !== '"') {
    return null;
  } // ok
  return i;
}

function invalidates_element_refinement(a: Array<?string>) {
  let i = 0;
  if (a[i] != null) {
    i++;
    a[i] as string; // error
  }
  if (a[i] != null) {
    i = i + 1;
    a[i] as string; // error
  }
  if (a[i] != null) {
    i += 1;
    a[i] as string; // error
  }
  if (a[i] != null) {
    i = a[i].length; // ok, read before write
    a[i] as string; // error
  }
}

function invalidates_nested_and_member_after_elem(
  a: Array<?{p: ?string}>,
  b: Array<number>,
) {
  let i = 0;
  if (a[i]?.p != null) {
    i++;
    a[i]?.p as string; // error
  }
  if (a[b[i]] != null) {
    i++;
    a[b[i]] as {p: ?string}; // error
  }
  if (a[b[i]] != null) {
    b = [1];
    a[b[i]] as {p: ?string}; // error
  }
}

function keeps_static_and_unrelated_refinements(
  a: Array<?string>,
  obj: {b: ?string, i: number},
) {
  let i = 0;
  let j = 0;
  if (a[0] != null && obj.b != null && a[i] != null && a[obj.i] != null) {
    j++;
    a[i] as string; // ok
    i++;
    a[0] as string; // ok
    obj.b as string; // ok
    a[obj.i] as string; // ok (`i` is a property name, not local `i`)
    obj = {b: null, i: 1};
    a[obj.i] as string; // error (`obj` changed)
  }
}

function for_loop_refinements(a: Array<?string>, obj: {b: ?string}) {
  if (a[0] != null && obj.b != null) {
    for (let i = 0; i < a.length; i++) {
      a[0] as string; // ok
      obj.b as string; // ok
      if (a[i] != null) {
        a[i] as string; // ok
      }
    }
    a[0] as string; // ok
    obj.b as string; // ok
  }

  for (let i = 0; a[i] != null; i++) {
    a[i] as string; // ok
  }

  let k = 0;
  if (a[k] != null) {
    for (; k < a.length; k++) {
      a[k] as string; // error (`k` mutated by loop)
    }
  }
}

function while_loop_refinements(a: Array<?string>) {
  let i = 0;
  while (a[i] != null) {
    a[i] as string; // ok
    i++;
    a[i] as string; // error
  }
}

function shadowed_index_scope(a: Array<?string>) {
  const i = 1;
  {
    const i = 0;
    if (a[i] == null) {
      return;
    }
    a[i] as string; // ok
  }
  a[i] as string; // error (inner `i` left scope)
}

function shadowed_type_does_not_invalidate(a: Array<?string>) {
  const i = 0;
  if (a[i] != null) {
    {
      type i = number;
      const _x: i = 1;
    }
    a[i] as string; // ok
  }
}
