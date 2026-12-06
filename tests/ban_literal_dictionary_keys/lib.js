// Libdefs are NOT exempt from experimental.ban_literal_dictionary_keys.
declare type LibBanned = {[key: 'a']: number}; // error
declare type LibOk = {[key: string]: number}; // ok

declare interface LibIface {
  [key: 'a' | 'b']: number; // error
}

declare interface LibIfaceOk {
  [key: string]: number; // ok
}

declare class LibClass {
  [key: 1]: number; // error
  static [key: true]: string; // error
}

declare module 'lib_mod' {
  declare export type ModBanned = {[key: 'x']: number}; // error
  declare export type ModOk = {[key: string]: number}; // ok
}
