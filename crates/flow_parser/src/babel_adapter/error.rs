/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::fmt;

use crate::loc::Loc;

#[derive(Debug)]
pub enum BabelLoweringError {
    Syntax { message: String, loc: Loc },
}

impl fmt::Display for BabelLoweringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { message, .. } => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for BabelLoweringError {}

impl BabelLoweringError {
    pub(crate) fn syntax(loc: &Loc, message: impl Into<String>) -> Self {
        Self::Syntax {
            message: message.into(),
            loc: loc.clone(),
        }
    }
}
