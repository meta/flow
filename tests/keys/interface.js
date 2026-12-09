interface WithDict {
  [key: number]: number;
}

interface WithProps {
  a: number;
  method(): void;
}

interface WithBoth {
  [key: number]: number;
  a: number;
  method(): void; // non-own and ignored
}

declare const n: number;

n as keyof WithDict; // OK
'xxx' as keyof WithDict; // ERROR

'a' as keyof WithProps; // OK
'xxx' as keyof WithProps; // ERROR

'a' as keyof WithBoth; // OK
n as keyof WithBoth; // OK
'xxx' as keyof WithBoth; // ERROR
