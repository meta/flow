import {AbstractLiteralBase} from './literal_keys_lib';

class ConcreteGood extends AbstractLiteralBase {
  'lit-prop': number = 1;
  'lit-meth'(): string {
    return 'ok';
  }
  0: boolean = true;
  1(): number {
    return 1;
  }
}

class ConcreteMissing extends AbstractLiteralBase {} // ERROR: missing abstract members

abstract class BadAbstract {
  private abstract 'priv-prop': number; // ERROR: abstract private member
  private abstract 0(): void; // ERROR: abstract private member
  abstract readonly 2: number; // OK
  abstract 1e309: number; // ERROR: non-finite number literal
  abstract 1n: number; // ERROR: unsupported key
}

const g = new ConcreteGood();
g['lit-prop'] as number; // OK
g['lit-meth']() as string; // OK
g[0] as boolean; // OK
g[1]() as number; // OK
