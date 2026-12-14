/**
 * @flow
 * @jsxRuntime automatic
 * @jsx foo.bar
 */

declare const foo: {bar(...args: any): void};

function dead() {
  return;
  <hello />;
}
