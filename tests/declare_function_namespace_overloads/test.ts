// An overloaded declared function merged with a namespace is one function and namespace: its
// overloads, the values of the namespace as statics, and the types of the namespace.

declare function test(name: string, fn?: test.TestFn): void;
declare function test(fn: test.TestFn): void;
declare namespace test {
  interface TestFn {
    (done: () => void): void;
  }
  const timeout: number;
}

const fn: test.TestFn = done => done();
const timeout: number = test.timeout;
test('name', done => done());
test(done => done());

const badFn: test.TestFn = 1; // ERROR
const badTimeout: string = test.timeout; // ERROR
test(true); // ERROR

export {};
