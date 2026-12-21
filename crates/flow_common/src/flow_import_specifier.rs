/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;

#[derive(
    Debug,
    Clone,
    Dupe,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize
)]
pub struct Userland(FlowSmolStr);

impl Userland {
    pub fn from_smol_str(x: FlowSmolStr) -> Self {
        Self(x)
    }

    pub fn map(&self, f: impl FnOnce(&str) -> FlowSmolStr) -> Self {
        Self(f(&self.0))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(self) -> FlowSmolStr {
        self.0
    }

    pub fn display(&self) -> &str {
        &self.0
    }

    #[inline]
    pub fn clone_unshared(&self) -> Self {
        Self(self.0.clone_unshared())
    }
}

#[derive(
    Debug,
    Clone,
    Dupe,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize
)]
pub enum FlowImportSpecifier {
    Userland(Userland),
}

impl FlowImportSpecifier {
    pub fn userland(x: FlowSmolStr) -> Self {
        Self::Userland(Userland(x))
    }
}

/// A parsed wildcard ambient module pattern containing exactly one `*`:
/// `prefix*suffix`, where neither `prefix` nor `suffix` contains `*`.
#[derive(Debug, Clone, Dupe, PartialEq, Eq)]
pub struct WildcardModulePattern {
    prefix: FlowSmolStr,
    suffix: FlowSmolStr,
}

impl WildcardModulePattern {
    /// Parses a `declare module` name containing a single `*` wildcard.
    /// Returns `None` if the name has no `*` or more than one `*`.
    pub fn parse(name: &str) -> Option<Self> {
        let (prefix, suffix) = name.split_once('*')?;
        if suffix.contains('*') {
            return None;
        }
        Some(Self {
            prefix: FlowSmolStr::new(prefix),
            suffix: FlowSmolStr::new(suffix),
        })
    }

    /// Returns the text matched by `*` if `candidate` matches `prefix*suffix`
    /// with non-overlapping prefix and suffix.
    pub fn matched_text<'a>(&self, candidate: &'a str) -> Option<&'a str> {
        candidate
            .strip_prefix(self.prefix.as_str())?
            .strip_suffix(self.suffix.as_str())
    }

    /// Returns whether `candidate` matches `prefix*suffix`, where `*` matches
    /// zero or more characters and `prefix` and `suffix` do not overlap.
    pub fn matches(&self, candidate: &str) -> bool {
        self.matched_text(candidate).is_some()
    }

    /// Specificity key for ranking matching wildcard patterns: longest prefix
    /// first, breaking ties by longest suffix (e.g. `*.module.css` over `*.css`
    /// over `*`, and `foo/*.css` over `foo/*`). For any fixed candidate,
    /// `(prefix.len(), suffix.len())` is unique across distinct matching patterns.
    pub fn specificity(&self) -> (usize, usize) {
        (self.prefix.len(), self.suffix.len())
    }
}

/// Returns whether a `declare module` pattern has more than one `*` wildcard.
pub fn has_multiple_wildcards(name: &str) -> bool {
    name.split_once('*')
        .is_some_and(|(_, rest)| rest.contains('*'))
}

/// Extracts single-wildcard module entries and sorts them in descending order
/// of specificity so the first matching entry is always the unique best match.
pub fn collect_wildcard_patterns<V>(
    iter: impl IntoIterator<Item = (FlowSmolStr, V)>,
) -> Vec<(WildcardModulePattern, FlowSmolStr, V)> {
    let mut patterns: Vec<_> = iter
        .into_iter()
        .filter_map(|(name, value)| {
            let pattern = WildcardModulePattern::parse(name.as_str())?;
            Some((pattern, name, value))
        })
        .collect();
    patterns.sort_by_key(|(pattern, _, _)| std::cmp::Reverse(pattern.specificity()));
    patterns
}

/// Finds the best matching wildcard entry for `candidate` from a slice sorted
/// by `collect_wildcard_patterns`.
pub fn find_wildcard_match<'a, V>(
    patterns: &'a [(WildcardModulePattern, FlowSmolStr, V)],
    candidate: &str,
) -> Option<(&'a FlowSmolStr, &'a V)> {
    patterns
        .iter()
        .find(|(pattern, _, _)| pattern.matches(candidate))
        .map(|(_, name, value)| (name, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_and_multiple_wildcards() {
        assert_eq!(WildcardModulePattern::parse("react"), None);
        assert!(!has_multiple_wildcards("react"));

        assert_eq!(WildcardModulePattern::parse("a*b*c"), None);
        assert!(has_multiple_wildcards("a*b*c"));

        assert_eq!(WildcardModulePattern::parse("**"), None);
        assert!(has_multiple_wildcards("**"));

        let star = WildcardModulePattern::parse("*").unwrap();
        assert!(star.matches(""));
        assert!(star.matches("anything"));
        assert!(!has_multiple_wildcards("*"));

        let css = WildcardModulePattern::parse("*.css").unwrap();
        assert!(css.matches("./foo.css"));
        assert!(css.matches(".css"));
        assert!(!css.matches("css"));
        assert!(!css.matches("./foo.css.bak"));

        let overlap = WildcardModulePattern::parse("a*a").unwrap();
        assert!(!overlap.matches("a"));
        assert!(overlap.matches("aa"));
        assert!(overlap.matches("aba"));
    }

    #[test]
    fn test_wildcard_specificity_ranking() {
        let entries = [
            ("*", "star"),
            ("*.css", "css"),
            ("*.module.css", "module-css"),
            ("*?raw", "raw"),
            ("*.svg?raw", "svg-raw"),
            ("foo/*", "foo"),
            ("foo/*.css", "foo-css"),
            ("foo/bar/*", "foo-bar"),
            ("a*b*c", "invalid"),
            ("exact", "exact"),
        ];
        let patterns =
            collect_wildcard_patterns(entries.into_iter().map(|(k, v)| (FlowSmolStr::new(k), v)));

        let lookup = |s: &str| find_wildcard_match(&patterns, s).map(|(_, v)| *v);
        assert_eq!(lookup("anything"), Some("star"));
        assert_eq!(lookup("./a.css"), Some("css"));
        assert_eq!(lookup("./a.module.css"), Some("module-css"));
        assert_eq!(lookup("./a.txt?raw"), Some("raw"));
        assert_eq!(lookup("./a.svg?raw"), Some("svg-raw"));
        assert_eq!(lookup("foo/x"), Some("foo"));
        assert_eq!(lookup("foo/x.css"), Some("foo-css"));
        assert_eq!(lookup("foo/bar/x.css"), Some("foo-bar"));
        assert_eq!(lookup("foo/bar.module.css"), Some("foo-css"));
        assert_eq!(lookup("axbyc"), Some("star"));
    }
}
