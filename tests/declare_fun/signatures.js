function f(x: number): string;
function f(x: string): number;
function f(x: unknown): unknown {
  return x;
}

f(0) as string; // OK
f("hello") as number; // OK

export function e(x: number): string;
export function e(x: unknown): unknown {
  return x;
}

hook useH(x: number): string;
hook useH(x: unknown): unknown {
  return x;
}

function missing(x: number): void; // error: no implementation

function separated(x: number): void; // error: not immediately followed
const y = 1;
function separated(x: unknown): void {}

export function exportedSignature(x: number): string; // error: the implementation is not exported
function exportedSignature(x: unknown): unknown {
  return x;
}
