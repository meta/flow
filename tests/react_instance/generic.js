import * as React from 'react';

component Comp(ref: React.RefSetter<{yep3: true, ...}>) { return null; }

function componentTypeBound<T extends React.ComponentType<any>>(inst: React.ElementRef<T>): void {
  if (inst) {} // OK
}

function componentBound<T extends typeof Comp>(inst: React.ElementRef<T>): void {
  if (inst) {
    inst.yep3; // OK
  }
}

hook useComponentTypeBound<T extends React.ComponentType<any>>(
  ref: React.RefSetter<React.ElementRef<T>>,
  inst: React.ElementRef<T>,
): void {
  React.useImperativeHandle(ref, () => inst); // OK
}

function intrinsicBound<T extends 'foo' | 'bar'>(inst: React.ElementRef<T>): void {
  if (inst) {} // OK
}

function stringBound<T extends string>(inst: React.ElementRef<T>): void { // Error: `T` may not be an intrinsic element
  if (inst) {}
}
