type MappedSemi<O extends {...}> = {
  [K in keyof O]: O[K];
};
type MappedBare<O extends {...}> = {[K in keyof O]: O[K]};
type Exact = {a: string};
