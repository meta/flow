declare const tag: <T>(strings: TemplateStringsArray) => T;

const x: string = tag<string>`hello`; // ok
tag<number>`hello` as empty; // ERROR
