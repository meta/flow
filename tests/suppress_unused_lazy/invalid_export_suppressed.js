// @flow

// dependent of b with a suppressed signature verification error

import {b} from './b';

function bar() {
  // $FlowFixMe[invalid-export]
  module.exports = 1;
}
