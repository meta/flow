// An interface can extend the utility types `Partial`, `Required` and `Readonly`
declare module "writers" {
    interface Writer {
        write(chunk: string): void;
        end(): void;
    }
    interface PartialWriter extends Partial<Writer> {
        write(chunk: string): void;
    }
    interface Options {
        depth?: number;
    }
    interface Context extends Required<Options> {
        stylize(text: string): string;
    }
    interface Frozen extends Readonly<{ size: number }> {}

    interface BaseTableProps<T extends Record<string, unknown>> {
        data?: T[];
        idKey?: (item: T) => string;
        plugins?: string[];
    }
    interface TableProps<T extends Record<string, unknown>> extends Omit<BaseTableProps<T>, 'plugins'> {
        density?: 'compact';
    }
    type BaseRowObj<T extends Record<string, unknown>> = {
        data?: T[];
        idKey?: (item: T) => string;
        plugins?: string[];
    };
    interface TablePropsFromObj<T extends Record<string, unknown>> extends Omit<BaseRowObj<T>, 'plugins'> {
        density?: 'compact';
    }
    export const renderTable: <T extends Record<string, unknown>>(props: TableProps<T>) => T[];
    export const renderTableFromObj: <T extends Record<string, unknown>>(props: TablePropsFromObj<T>) => T[];

    // Regression: recursive conditional super must terminate without stack overflow
    interface LoopBox<U> { v: U; }
    type LoopSuper<T> = { p: LoopSub<[T]> } extends { p: LoopBox<infer U> } ? { k: U } : {};
    interface LoopSub<T> extends LoopSuper<T> { w: T; }
    export const readLoopBox: <V>(x: LoopBox<V>) => V;
    export const loopSub: LoopSub<number>;

    // Regression: Pick<Base<T>, K> with unsolved marker K must not corrupt K with excess keys
    interface PickBase<T> { a: T; b: string; }
    interface PickSub<T, K extends keyof PickBase<T>> extends Pick<PickBase<T>, K> { extra: number; }
    export const readPickSub: <T, K extends keyof PickBase<T>>(x: PickSub<T, K>, k: K) => [T, K];

    // Regression: inline interface from Omit super (ALocId::none) must not false-match unrelated Omit in union
    interface LeftBase { left: string; skip: boolean; }
    interface RightBase { right: number; skip: boolean; }
    interface LeftDerived extends Omit<LeftBase, 'skip'> {}
    export const matchUnion: <T>(x: Omit<RightBase, 'skip'> | T) => T;
    export const leftDerived: LeftDerived;
}
