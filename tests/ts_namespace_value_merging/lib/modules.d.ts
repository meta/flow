// A namespace with values merges into an earlier namespace of the same name
declare module "path-like" {
    namespace path {
        interface ParsedPath {
            root: string;
        }
        function parse(path: string): ParsedPath;
    }
    namespace path {
        export {
            path as posix,
        };
    }
    namespace path {
        const sep: string;
        class Box<T> {
            value: T;
        }
    }
    const separator: typeof path.sep;
    const box: path.Box<number>;
    export = path;
}
