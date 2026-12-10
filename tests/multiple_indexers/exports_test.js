// @flow
// Annotation inference (`export type`) with union-keyed multiple indexers
export type ExportedO = {
  [k: `a${string}` | `b${string}`]: number,
  [k: string]: string,
};
export type V1 = ExportedO['a'];
export type V2 = FormLike[0];
