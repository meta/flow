type Alias = string;

declare class C {
  [Alias]: number; // error
  static [Alias]: string; // error
}

declare class Labeled {
  [key: string]: number; // ok
  static [key: number]: string; // ok
}

declare class Computed {
  ['a']: number; // ok
}

interface I {
  [Alias]: number; // error
}

interface LabeledI {
  [key: string]: number; // ok
}
