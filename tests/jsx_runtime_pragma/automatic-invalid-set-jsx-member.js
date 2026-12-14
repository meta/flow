/**
 * @flow
 * @jsxRuntime automatic
 * @jsx foo.bar
 */

function mk() {
  return <hello />;
}

const foo = {bar: (...args: any) => 1};

<hello /> as number;
mk() as number;
