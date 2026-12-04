{
  declare const xs: Array<string>;

  const result = Object.groupBy(xs, (item: string) => item.length === 1 ? 'single' as const : 'other' as const);
  result as Partial<Record<'single' | 'other', Array<string>>>; // OK
  result as {single?: Array<string>, other?: Array<string>}; // OK
  result as {single: Array<string>, other: Array<string>}; // ERROR
}
