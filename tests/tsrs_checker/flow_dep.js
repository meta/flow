// @flow

export type FlowRecord = {
  readonly count: number,
  readonly label: string,
};

export function makeFlowRecord(count: number, label: string): FlowRecord {
  return { count, label };
}
