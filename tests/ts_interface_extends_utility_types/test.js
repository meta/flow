import type {PartialWriter, Context, Frozen} from 'writers';
import {
  renderTable,
  renderTableFromObj,
  readLoopBox,
  loopSub,
  readPickSub,
  matchUnion,
  leftDerived,
} from 'writers';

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

declare const rows: Array<{id: string, recordType: string}>;
const t1 = renderTable({
  data: rows,
  density: 'compact',
  idKey: ({id, recordType}) => `${recordType}:${id}`,
});
t1 as Array<{id: string, recordType: string}>; // OK
t1 as Array<number>; // ERROR

const t2 = renderTableFromObj({
  data: rows,
  density: 'compact',
  idKey: ({id, recordType}) => `${recordType}:${id}`,
});
t2 as Array<{id: string, recordType: string}>; // OK
t2 as Array<number>; // ERROR

readLoopBox(loopSub); // ERROR (incompatible, must not stack overflow)

declare const pickObj: {a: number, b: string, foo: boolean, extra: number};
const [_pt, pk] = readPickSub(pickObj, 'a');
pk as 'a'; // OK: K must not be polluted with 'b' | 'foo'

const matched = matchUnion(leftDerived);
matched.left as string; // OK: must match T, not Omit<RightBase, 'skip'> via ALocId::none()
