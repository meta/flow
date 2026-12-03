// The namespace merged with the class exports the class itself
declare module "emitter" {
    type EventNames<Events, Name extends string> = {} extends Events ? string : Name | (keyof Events & string);
    class Emitter<Events = any> {
        on<Name extends string>(name: EventNames<Events, Name>): this;
    }
    namespace Emitter {
        export { Emitter };
    }
    export = Emitter;
}

declare module "readable" {
    import { Emitter } from "emitter";
    class Readable extends Emitter {
        on(name: string): this;
    }
    export = Readable;
}
