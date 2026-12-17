interface Iter {
  @@iterator(): Iterator<string>; // error
}
