/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

process.pid as number;
declare const ev: process.Event;
ev as string;

scriptCond.x as number;
flowThenTsSame as number;
new AbortController().signal as AbortSignal;
console.log('ok');
augDup as number;
importedSame as number;

process.pid as string; // ERROR
