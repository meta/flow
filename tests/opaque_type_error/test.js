export opaque type ID = number;

export function addition(x: ID, y: ID) : ID {
    return x + y;
}

export function expose(x: ID) : number {
    return x;
}

export function hide(x: number) : ID {
    return x;
}

opaque type MyNum = number;
"hello" as MyNum // Error: string ~> number

export opaque type Str = string;

export function makeStr(): Str {
    return "hello";
}

declare function isNum(x: unknown): x is number;

function compareLocalOpaque(opq: Str) {
    const x = opq ?? null;
    x !== null; // Error: Str's underlying `string` is visible here
    if (opq === null) { // Error: invalid-compare (Str is locally string)
        opq as empty; // OK: Str is locally string
    }
    if (opq === undefined) {
        opq as empty; // OK: Str is locally string
    }
    if (isNum(opq)) {
        opq as empty; // OK: Str is locally string, disjoint from number
    }
}
