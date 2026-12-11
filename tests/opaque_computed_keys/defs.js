export opaque type Op: string = 'special';

export const op: Op = 'special';

const obj = {[op]: 'abc'};

obj as Readonly<{[K in Op]: string}>;
obj as {[K in Op]: string};

obj as {[key: string]: string};
obj as {['special']: string};

obj as {['other']: string}; // error: 'other' missing, 'special' extra

export opaque type KeyA: 'a' = 'a';
export opaque type KeyB: 'b' = 'b';
