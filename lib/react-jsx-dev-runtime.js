/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow
 */

import typeof {Fragment as ReactFragment} from "react";

export {Fragment} from "react";
export type {JSX} from "react";

export interface JSXSource {
  /**
   * The source file where the element originates from.
   */
  fileName?: string | undefined;
  /**
   * The line number where the element was created.
   */
  lineNumber?: number | undefined;
  /**
   * The column number where the element was created.
   */
  columnNumber?: number | undefined;
}

/**
 * Like `createElement`, intentionally fully opaque. Use JSX instead.
 */
declare export const jsxDEV: React$CreateElement;

// The runtime is CommonJS, so a default import gets the module object.
declare export default {
  readonly Fragment: ReactFragment,
  readonly jsxDEV: React$CreateElement,
};
