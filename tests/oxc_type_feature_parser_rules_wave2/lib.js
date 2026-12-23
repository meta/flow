// Library definitions are parsed with the oxc rules too.
declare type LibMapped<O extends {...}> = {
  [K in keyof O]: O[K], // error
};
