export declare abstract class Base<T> {
  abstract get(): T;
  static make(): number;
}

export declare class Concrete {
  constructor(x: string);
  c: string;
}

type BaseCtor = typeof Base;
type ConcreteCtor = typeof Concrete;

export interface BaseConstructor extends BaseCtor {
  extra(): void;
}

export interface ConcreteConstructor extends ConcreteCtor {}

export declare var BaseValue: BaseConstructor;
export declare var ConcreteValue: ConcreteConstructor;
