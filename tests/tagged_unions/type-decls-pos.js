/* @flow */

type DataBase = {
  id: string,
  name: string,
};

type UserData = {
  id: string,
  name: string,
  kind: 'user',
};

type SystemData = {
  id: string,
  name: string,
  kind: 'system',
};

declare type Data = UserData | SystemData;

const data: Data = {
  id: '',
  name: '',
  kind: 'system',
};

if (data.kind === 'system') {
  data as SystemData;
}

function intersectionTag<T extends string>(
  x: {kind: T & 'a', a: 1} | {kind: 'c', c: 2},
  reversed: {kind: 'a' & T, a: 1} | {kind: 'c', c: 2},
) {
  if (x.kind === 'c') {
    x.c as 2;
  } else {
    x.a as 1;
  }
  if (reversed.kind === 'c') {
    reversed.c as 2;
  }
}

function unionTag<T extends string>(
  x: {kind: T & ('a' | 'b'), a: 1} | {kind: 'c' | 'd', c: 2},
  tag: 'c' | 'd',
) {
  if (x.kind === tag) {
    x.c as 2;
  }
}

function negativeTag<T extends string>(
  x: {kind: T & 'a', a: 1} | {kind: 'a', a: 1} | {kind: 'c', c: 2},
) {
  if (x.kind !== 'a') {
    x.c as 2;
  }
}
