import * as React from 'react';

interface Callable<Props> {
  (props: Props): React.Node;
  readonly $$typeof: symbol;
}

declare const CallableComponent: Callable<{value: string, onChange: (value: string) => void}>;

<CallableComponent value="ready" onChange={value => { value as string; }} />;

const componentValue: component(value: string, onChange: (value: string) => void) = CallableComponent;

interface GenericCallable {
  <T>(props: {value: T, onChange: (value: T) => void}): React.Node;
}

declare const GenericComponent: GenericCallable;

<GenericComponent<number> value={42} onChange={value => { value as number; }} />;

declare component First();
declare component Second();

interface Echo {
  <T extends React.Node>(props: {value: T}): T;
}
declare const EchoComponent: Echo;
const consistent: component(value: renders First) renders First = EchoComponent;
const inconsistent: component(value: renders Second) renders First = EchoComponent; // error
