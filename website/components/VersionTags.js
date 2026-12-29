/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @format
 */

'use strict';

import * as React from 'react';

export function SinceVersion({
  version,
  byDefault = false,
}: {
  version: string,
  byDefault?: boolean,
}): React.MixedElement {
  const label = byDefault ? 'Enabled by default in' : 'Added in';
  return (
    <span className="version added" title={`${label} ${version}`}>
      &ge;{version}
    </span>
  );
}

export function UntilVersion({version}: {version: string}): React.MixedElement {
  return (
    <span className="version removed" title={`Removed after ${version}`}>
      &le;{version}
    </span>
  );
}
