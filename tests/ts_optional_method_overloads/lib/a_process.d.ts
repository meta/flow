/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

type SendHandle = { kind: 'handle' };
interface MessageOptions {
  keepOpen?: boolean;
}

declare namespace NodeJS {
  interface Process {
    send?(
      message: any,
      sendHandle?: SendHandle,
      options?: MessageOptions,
      callback?: (error: Error | null) => void,
    ): boolean;
    send?(
      message: any,
      sendHandle: SendHandle,
      callback?: (error: Error | null) => void,
    ): boolean;
    send?(message: any, callback: (error: Error | null) => void): boolean;
  }
}

declare var proc: NodeJS.Process;

interface GlobalMerged {
  pick?(x: string): number;
}
declare var globalMerged: GlobalMerged;
