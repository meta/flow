// Library definitions are parsed without the oxc rules.
declare type LibMapped<O extends {...}> = {
  [K in keyof O]: O[K], // ok
};
