type Mapped<O extends {...}> = {
  [K in keyof O]: O[K], // ok under wave1
};
