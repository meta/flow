import * as Test from './test';
import type {ID, Str} from './test';

opaque type ID2 = number;

3 as ID; // Error: number ~> ID

function bad1(x: number) : ID { // Error: number ~> ID
    return x;
}

function bad2(x: ID) : ID {
    return Test.hide(x); // Error: ID ~> number
}

function bad3(x: ID) : ID2 {
    return x; // Error: ID ~> ID2
}

function bad4(x: ID2) : ID { // Error: ID2 ~> ID
    return x;
}

declare function isNum(x: unknown): x is number;

function compareImportedOpaque(opq: Str) {
    const x = opq ?? null;
    x !== null; // OK: Str is opaque outside its defining file
    const y = Test.makeStr() ?? null;
    y !== null; // OK: Str is opaque outside its defining file
    if (opq === null) {
        opq as empty; // Error: Str is opaque here (upper bound is unknown)
    }
    if (opq === undefined) {
        opq as empty; // Error: Str is opaque here (upper bound is unknown)
    }
    if (isNum(opq)) {
        opq as empty; // Error: Str is opaque here, not disjoint from number
    }
}
