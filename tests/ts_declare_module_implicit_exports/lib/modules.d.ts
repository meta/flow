// Without an export declaration, each declaration is exported, even next to an `export` modifier
declare module "export-modifier" {
    export class Exported {}
    class Implicit {}
    function implicitFunction(): string;
    const implicitValue: number;
    interface ImplicitInterface {
        x: number;
    }
    type ImplicitAlias = string;
    namespace ImplicitNamespace {
        const value: string;
    }
}

declare module "export-import" {
    namespace Inner {
        const value: string;
    }
    export import aliased = Inner.value;
    class Implicit {}
    interface ImplicitInterface {
        x: number;
    }
}

// An export declaration exports only what it lists
declare module "export-list" {
    class Listed {}
    class Hidden {}
    export { Listed };
}

declare module "export-star" {
    class Hidden {}
    export * from "export-list";
}

declare module "export-default" {
    class Hidden {}
    const value: number;
    export default value;
}
