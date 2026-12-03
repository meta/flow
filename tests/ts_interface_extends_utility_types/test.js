import type {PartialWriter, Context, Frozen} from 'writers';

declare const writer: PartialWriter;
writer.write('a');
writer.end?.();
declare const context: Context;
context.depth as number;
declare const frozen: Frozen;
frozen.size as number;

writer.end(); // ERROR
context.depth as string; // ERROR
frozen.size = 1; // ERROR
