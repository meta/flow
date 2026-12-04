// flowlint uninitialized-instance-property:error

class VoidableMaybe {
  p: void & ?number;
}

class VoidableVoid {
  p: void & void;
}

class VoidableNested {
  p: (void & ?number) & ?string;
}

class NonVoidable {
  p: void & number; // ERROR: empty is not voidable
}
