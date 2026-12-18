import * as React from 'react';

interface Base {
  onChange(value: number): void;
}
interface Props extends Base {
  value: number;
  label?: string;
}

component Input(...props: Props) {
  return props.value;
}

declare const props: Props;
const config: React.ComponentProps<typeof Input> = props;
config.value = 1; // error: readonly
const C: React.ComponentType<Props> = Input;
<C value={1} onChange={value => { value as number; }} />;
<C value={1} />; // error: missing onChange

declare function Fn(props: Props): null;
const fnProps: React.ComponentProps<typeof Fn> = props;
const key: keyof React.ComponentProps<typeof Input> = 'onChange';

declare const WithLabel: component(title: string, ...Props);
<WithLabel title="ok" value={1} onChange={() => {}} />;
<WithLabel value={1} onChange={() => {}} />; // error: missing title

interface Extra<T> { readonly extra: T; }
declare const Combined: component(...(Props & Extra<number>));
declare const combined: Props & Extra<number>;
const combinedConfig: React.ComponentProps<typeof Combined> = combined;

class NotProps { value: number = 0; }
declare const BadClass: React.ComponentType<NotProps>; // error: not a props object
declare const BadArray: React.FC<Array<string>>; // error: not a props object
<BadClass value={1} />;
<BadArray />;

interface Callable { (): number; }
component Bad(...props: Callable & Props) { // error: JSX cannot supply a callable props object
  return props();
}
