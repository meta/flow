/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Minimal `oxc_compat` subset used by `side_effects` analysis.

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EngineTargets;

impl EngineTargets {
    pub fn supports_es_feature(&self, _feature: ESFeature) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ESFeature {
    ES2015RegExpConstructorCanAlterFlags,
    ES2015StickyRegex,
    ES2015UnicodeRegex,
    ES2018DotallRegex,
    ES2018LookbehindRegex,
    ES2018NamedCapturingGroupsRegex,
    ES2018UnicodePropertyRegex,
    ES2022MatchIndicesRegex,
    ES2024UnicodeSetsRegex,
    ES2025DuplicateNamedCapturingGroupsRegex,
    ES2025RegexpModifiers,
}
