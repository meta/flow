export interface BaseIface {
  readonly _zod: {def: string};
}

export interface MidIface extends BaseIface {}

export interface SubIface extends MidIface {
  name: string;
}

export declare class Connection {
  _closedCallback: () => void;
}

export interface TsDict {
  [key: string]: number;
}
