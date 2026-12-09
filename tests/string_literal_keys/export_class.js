export class ExportedClass {
  '1prop' = 1;
  'some-value': null;
  static 'static-prop' = 's';
  'constructor'(x: string) {}
  'foo-bar'(x: number): boolean {
    return x > 0;
  }
  static 'static-meth'(): number {
    return 1;
  }
  get 'acc'(): string {
    return 'a';
  }
  set 'acc'(v: string) {}
}

export class ExportedMissingAnnot {
  'missing'; // ERROR: signature-verification-failure + missing-local-annot
}
