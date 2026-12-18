import {useState, createContext} from 'react'; // ERROR: stock-only export

hook useCounter() {
  const pair = useState<number>(0);
  pair[1](1);
  pair[1]((prev: number) => prev + 1); // ERROR: value-only setter
}

const values: Set<number> = new Set([1, 2]);
Iterator.from(values).map(n => n + 1).toArray()[0] as number;

type ComponentWithRest = component(...{id: number});
type InterfaceRest = component(...interface {id: number});
type ArrayRest = component(...Array<string>); // error
