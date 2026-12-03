// A mapped type over a function maps the properties of the function
declare module "assert-like" {
    function assert(value: unknown): asserts value;
    namespace assert {
        type MethodNames = "ok" | "equal";
        function ok(value: unknown): asserts value;
        function equal(actual: unknown, expected: unknown): void;
        const strict: boolean;
        interface Assert extends Pick<typeof assert, MethodNames> {}
        type ReadonlyAssert = Readonly<typeof assert>;
        type PartialAssert = Partial<typeof assert>;
    }
    export = assert;
}
