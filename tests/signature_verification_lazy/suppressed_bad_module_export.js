// @flow

function foo() {
  // $FlowFixMe[invalid-export]
  module.exports = 1;
}
