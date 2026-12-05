declare module '*.txt' {
  const text: string;
  export default text;
}

declare module '*.shorthand';

declare module 'self-ts/*' {
  export {Foo} from 'self-ts/base';
}
