/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

#[cfg(target_pointer_width = "32")]
pub mod assert_layouts;
pub mod utf8_to_utf16_visit;
