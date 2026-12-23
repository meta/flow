export function withRef<P extends {...}>(
  c: component(...P),
): component(ref?: number, ...{...P}) {
  return c as any;
}
