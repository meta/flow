//@flow

declare const f : (x: {foo: number, bar: string, 'foo.bar': boolean, '@@iterator': any}) => void;

f({      //
//  ^
