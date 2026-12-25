//@flow

declare const f : (x: {foo: number, bar: string, 'foo.bar': boolean}) => void;

f({ foo: 1, '
//           ^
