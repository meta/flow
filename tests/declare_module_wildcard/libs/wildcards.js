declare module '*.css' {
  declare export type CssMap = {readonly [key: string]: string};
  declare export default CssMap;
  declare export const cssKind: 'css';
}

declare module '*.module.css' {
  declare export default {readonly [key: string]: 'module-css'};
  declare export const cssKind: 'module-css';
}

declare module 'exact.css' {
  declare export default 'exact';
}

declare module 'foo/*' {
  declare export default 'foo';
  declare export const tag: 'foo';
}

declare module 'foo/*.css' {
  declare export default 'foo-css';
}

declare module 'foo/bar/*' {
  declare export default 'foo-bar';
}

declare module '*?raw' {
  declare export default 'raw';
}

declare module '*.svg?raw' {
  declare export default 'svg-raw';
}

declare module 'a*a' {
  declare export default 'aa';
}

declare module '*.svg' {
  declare export default 'svg-url';
  declare export const SvgIcon: () => string;
}

declare module 'consumer-in-lib' {
  import cssDefault, {type CssMap} from './from-lib.css';
  declare export const fromLib: typeof cssDefault;
  declare export type FromLibMap = CssMap;
  declare export * from 'foo/from-lib';
}

declare module '*.merged' {
  declare export type Shared = number;
  declare export const first: string;
}

declare module 'a*b*c' { // ERROR: multiple wildcards
  declare export default 'invalid';
}

// Cyclic / self-matching wildcards must not panic
declare module 'self-star/*' {
  declare export * from 'self-star/base';
}

declare module 'self-exports/*' {
  declare export const x: $Exports<'self-exports/base'>;
}

declare module 'cycle-a/*' {
  declare export * from 'cycle-b/x';
}

declare module 'cycle-b/*' {
  declare export * from 'cycle-a/x';
}
