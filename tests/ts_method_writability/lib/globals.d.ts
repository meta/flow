/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

interface CallSite {
  getFileName(): string | null;
}

interface ErrorConstructor {
  prepareStackTrace(err: Error, stackTraces: CallSite[]): any;
}
