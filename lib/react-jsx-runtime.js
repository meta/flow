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

/**
 * Like `createElement`, intentionally fully opaque. Use JSX instead.
 */
declare export const jsx: React$CreateElement;
declare export const jsxs: React$CreateElement;

// The runtime is CommonJS, so a default import gets the module object.
declare export default {
  readonly Fragment: ReactFragment,
  readonly jsx: React$CreateElement,
  readonly jsxs: React$CreateElement,
};
