// Resolving ServiceProps from the callback return does not infer AllProps
// through Omit. Explicit type arguments supply both types.
import * as React from 'react';

declare function connect<AllProps extends {...}, ServiceProps extends {...}>(
  mapToProps: (own: Omit<AllProps, keyof ServiceProps>) => ServiceProps,
): (c: React.ComponentType<AllProps>) => React.ComponentType<Omit<AllProps, keyof ServiceProps>>;

type Props = {title: string, description: string, ...};
type AllProps = {...Props, location?: string, ...};
declare function mapToProps(own: {location?: string, ...}): Props;
declare function Banner(props: Props): React.Node;

connect(mapToProps); // ERROR: AllProps is underconstrained
connect<AllProps, Props>(mapToProps)(Banner); // OK
