// @flow
import typed from './typed';
import untyped from './untyped';
import missing from 'anything-at-all';
import css from './a.css';
import png from './photo.png';
import lib from './libs/star'; // ERROR: cannot-import-global-libdef

typed as 'typed';
typed as 'star'; // ERROR

untyped as 'star';
untyped as number; // ERROR

missing as 'star';
missing as number; // ERROR

css as 'css';
css as 'star'; // ERROR

png as 'star';
png as number; // ERROR

declare module 'not-a-libdef' { // ERROR: NonLibdefToplevelDeclareModule
  declare export const leaked: StarType; // ERROR: cannot-resolve-name
}

// Rejected multi-wildcard 'a*b*c' must not shadow `declare module '*'`
import multiStar from 'a*b*c';
multiStar as 'star';
multiStar as number; // ERROR
