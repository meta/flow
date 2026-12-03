import path from 'path-like';

path.parse('') as {root: string};
path.posix.parse('') as {root: string};
path.sep as string;

path.sep as number; // ERROR
path.posix.parse('') as number; // ERROR
