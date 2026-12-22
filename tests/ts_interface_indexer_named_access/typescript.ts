export interface TSMap {
  [name: string]: number;
}

export declare const tsMap: TSMap;

const internalValue = tsMap.internalKey;
internalValue as number;
internalValue as string; // ERROR: the indexer value is a number

interface TSNumberMap {
  [index: number]: string;
}

declare const tsNumberMap: TSNumberMap;
tsNumberMap.applicationKey; // ERROR: a number indexer does not cover a named property

interface TSBaseMap {
  [name: string]: number;
}

interface TSDerivedMap extends TSBaseMap {}

declare const tsDerivedMap: TSDerivedMap;
const inheritedValue = tsDerivedMap.inheritedKey;
inheritedValue as number;
inheritedValue as string; // ERROR: inherited indexer value is a number
tsDerivedMap.writeKey = 1;
tsDerivedMap.badWrite = 'no'; // ERROR: writes use the inherited indexer value type

interface TSIndexedBase {
  [name: string]: unknown;
}

interface TSExplicitMethods {
  knownMethod(): number;
}

interface TSCombined extends TSIndexedBase, TSExplicitMethods {}

declare const tsCombined: TSCombined;
tsCombined.knownMethod() as number;

type MyPick<T, K extends keyof T> = {
  [P in K]: T[P];
};
type MyExclude<T, U> = T extends U ? never : T;
type MyOmit<T, K extends keyof any> = MyPick<T, MyExclude<keyof T, K>>;

interface TSAttrParent {
  'aria-label'?: string;
  omitted?: number;
}

interface TSAttrBase extends MyOmit<TSAttrParent, 'omitted'> {
  [key: `data-${string}`]: string | undefined;
}

interface TSAttrChild extends TSAttrBase {
  extra?: number;
}

export type TSAttrOmitted = MyOmit<TSAttrChild, 'extra'>;
export declare function checkTSAttrOmitted(props: TSAttrOmitted): void;

type ParentObjWithIndexer = {
  [key: `parent-${string}`]: number;
};

interface BaseOverParentObj extends ParentObjWithIndexer {
  [key: `base-${string}`]: string;
}

interface OtherSiblingIndexer {
  [key: `other-${string}`]: boolean;
}

export interface ChildOverParentObjAndOther extends BaseOverParentObj, OtherSiblingIndexer {}
export declare const childOverParentObj: ChildOverParentObjAndOther;
