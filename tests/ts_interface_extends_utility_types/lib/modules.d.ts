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
}
