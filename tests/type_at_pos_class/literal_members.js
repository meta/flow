class LiteralMembers {
  '1prop' = 1;
// ^
  0 = 'zero';
//^
  'foo-bar'(x: number): string {
// ^
    return String(x);
  }
  'constructor'(x: number) {}
// ^
}
