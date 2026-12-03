export declare class Readable {
  read(): string;
}
export declare class Writable {
  write(chunk: string): boolean;
}
export declare class Duplex extends Readable {
  end(): void;
}
export interface Duplex extends Writable {}

export interface Box<T> {
  value: T;
}
export interface Labeled {
  label: string;
}
export interface LabeledBox<T> extends Box<T> {}
export interface LabeledBox<T> extends Labeled {}

declare const duplex: Duplex;
duplex.read() as string;
duplex.write('chunk') as boolean;
duplex.write(1); // ERROR
export declare class Transform extends Duplex {
  write(chunk: string): boolean;
}
export function pipe(w: Writable): void {}
pipe(duplex);

declare const box: LabeledBox<number>;
box.label as string;
box.value as string; // ERROR
