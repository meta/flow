//@flow

declare const foo : { [Symbol.dispose]: void };
foo[ ]
//  ^

declare const bar : { [Symbol.asyncDispose]: Promise<void> };
bar[ ]
//  ^
