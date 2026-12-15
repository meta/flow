/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export interface User {
  id: number;
  name: string;
}

export function greet(user: User): string {
  return `Hello, ${user.name}`;
}

export function overload(x: number): number;
export function overload(x: string): string;
export function overload(x: number | string): number | string {
  return x;
}

export namespace Models {
  export interface Box<T> {
    value: T;
  }
  export interface LabeledBox<T> extends Box<T> {
    label: string;
  }
  export function wrap<T>(value: T): Box<T> {
    return { value };
  }
}

export enum Color {
  Red = 'red',
  Blue = 'blue',
}

export class TaggedItem {
  constructor(
    public readonly id: number,
    private readonly secret: string,
    public label: string = 'default',
  ) {}
}
