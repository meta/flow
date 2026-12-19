interface I_call {
  (): void;
}
declare const o_call: I_call;
({...o_call}) as {'$call': any, ...}; // error: a spread does not copy a call signature

interface I_index {
  [key: string]: number;
}
declare const o_index: I_index;
({...o_index}) as {'$key': any, ...}; // ok
({...o_index}) as {'$value': any, ...}; // ok
