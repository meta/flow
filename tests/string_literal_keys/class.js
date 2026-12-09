// Issue #8912 repro: string literal class fields
class A {
  '1prop' = 1;
  '2prop' = 'a';
  'some-value': null;
  'with space': null;
}
{
  const a = new A();
  a['1prop'] as number; // OK
  a['2prop'] as string; // OK
  a['some-value'] as null; // OK
  a['with space'] as null; // OK

  a['1prop'] as string; // ERROR
  a['2prop'] as number; // ERROR
  a['some-value'] as number; // ERROR
  a['with space'] as number; // ERROR
}

// Methods, statics, variance, and accessors
class B {
  static 'static-field' = 42;
  static 'static-method'(): string {
    return 'ok';
  }
  'foo-bar'(x: number): string {
    return String(x);
  }
  readonly 'ro': number = 1;
  writeonly 'wo': string = 'a';
  get 'acc'(): number {
    return 1;
  }
  set 'acc'(v: number) {}
}
{
  const b = new B();
  B['static-field'] as number; // OK
  B['static-method']() as string; // OK
  b['foo-bar'](1) as string; // OK
  b.ro as number; // OK
  b.wo = 'x'; // OK
  b.acc as number; // OK
  b.acc = 2; // OK

  B['static-field'] as empty; // ERROR
  B['static-method']() as empty; // ERROR
  b['foo-bar']('bad'); // ERROR
  b.ro = 2; // ERROR: read-only
  b.wo as string; // ERROR: write-only
  b.acc as empty; // ERROR
  b.acc = 'bad'; // ERROR
}

// String literal constructor, readonly init in constructor, and static `this`-returning literal method
class Ctor {
  'val': string;
  readonly 'ro-ctor': number;
  readonly x: number;
  'constructor'(x: string, n: number) {
    this['val'] = x;
    this['ro-ctor'] = n; // OK: readonly literal property initialized in constructor
    const a = (this.x = n); // OK: ScopeKind::Ctor active in string-literal constructor
  }
  mutate() {
    this['ro-ctor'] = 2; // ERROR: read-only outside constructor
  }
  static 'make'(): Class<this> {
    return this;
  }
}
class SubCtor extends Ctor {}
{
  const c = new Ctor('ok', 1);
  c.val as string; // OK
  c['ro-ctor'] as number; // OK
  Ctor['make']() as Class<Ctor>; // OK
  SubCtor['make']() as Class<SubCtor>; // OK
  new Ctor(123, 1); // ERROR
  Ctor['make']() as empty; // ERROR
}

// Generic class static literal method
class Gen<T> {
  static 's-meth'(): number {
    return 1;
  }
}
{
  Gen['s-meth']() as number; // OK
  Gen['s-meth']() as empty; // ERROR
}

// Inheritance and implements
interface I {
  'k-prop': number;
  'k-meth'(): string;
}
class Base implements I {
  'k-prop': number = 1;
  'k-meth'(): string {
    return 'base';
  }
}
class Sub extends Base {
  'k-meth'(): string {
    return super['k-meth']();
  }
}
{
  const s = new Sub();
  s['k-prop'] as number; // OK
  s['k-meth']() as string; // OK
  s['k-meth']() as empty; // ERROR
}

// Duplicates across identifier, string literal, and computed literal keys
class Dup {
  'dup' = 1;
  'dup' = 2; // ERROR: duplicate
  ident = 1;
  'ident' = 2; // ERROR: duplicate
  'comp' = 1;
  ['comp'] = 2; // ERROR: duplicate
}

// Missing local annotations
class MissingAnnot {
  'unannot'; // ERROR
  'expr' = 1 + 2; // ERROR
}
