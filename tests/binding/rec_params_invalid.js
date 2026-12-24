function visit_nested_array_pattern_regression() {
  type UnsupportedAnnotation = number;

  declare var arr1: Array<[string, UnsupportedAnnotation]>;
  arr1.forEach(([_, binding: UnsupportedAnnotation]) => 1); // parse error

  declare var arr2: Array<{ f: [string, UnsupportedAnnotation] }>;
  arr2.forEach(({ f: [_, binding: UnsupportedAnnotation] }) => 1); // parse error
}
