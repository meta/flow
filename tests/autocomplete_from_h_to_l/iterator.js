//@flow

declare const foo : { [Symbol.iterator]: Iterator<number> };
foo[ ]
//  ^

declare const bar : { [Symbol.asyncIterator]: AsyncIterator<number> };
bar[ ]
//  ^

function takesMap1(map: Map<number, string>) {
    map.si
//        ^
}

function takesMap2(map: Map<number, string>) {
    map.size
//        ^
}
