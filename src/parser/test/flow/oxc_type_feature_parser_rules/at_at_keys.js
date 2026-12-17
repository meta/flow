interface I {
  @@iterator(): Iterator<string>;
  @@asyncIterator(): AsyncIterator<string>;
  @@dispose(): void;
  @@asyncDispose(): Promise<void>;
  [Symbol.iterator](): Iterator<string>;
  [Symbol.dispose](): void;
}
declare class C {
  static @@iterator(): Iterator<string>;
}
