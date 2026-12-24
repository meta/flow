/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Required after optional across rest (TS1257)
type ReqAfterOpt = [boolean?, ...string[], number]; // ERROR
