// @lint-ignore-every LICENSELINT
//! Source positions and related helper functions.
//!
//! <https://doc.rust-lang.org/beta/nightly-rustc/rustc_span>

mod cmp;
mod edit_distance;
mod labeled_span;
#[cfg(feature = "serialize")]
mod serialize;
mod source_type;
mod span;

pub use cmp::ContentEq;
pub use edit_distance::best_match;
pub use edit_distance::min_edit_distance;
use flow_oxc_str::CompactStr;
use flow_oxc_str::Ident;
use flow_oxc_str::JSStr;
use flow_oxc_str::Str;
pub use labeled_span::LabeledSpan;
pub use source_type::FileExtension;
pub use source_type::Language;
pub use source_type::LanguageVariant;
pub use source_type::ModuleKind;
pub use source_type::SourceType;
pub use source_type::UnknownExtension;
pub use source_type::VALID_EXTENSIONS;
pub use span::GetSpan;
pub use span::GetSpanMut;
// Only here to make it available in `generated/assert_layouts` module
#[cfg(debug_assertions)]
use span::I32Dummy;
pub use span::SPAN;
pub use span::Span;

mod generated {
    #[cfg(debug_assertions)]
    mod assert_layouts;
    mod derive_dummy;
    #[cfg(feature = "serialize")]
    mod derive_estree;
}

#[doc(hidden)]
pub mod __internal {
    // Used by `format_compact_str!` macro defined in `flow_oxc_str`
    pub use compact_str::format_compact;
    // Used by `format_str!` and `format_ident!` macros defined in `flow_oxc_str`
    pub use flow_oxc_allocator::ArenaStringBuilder;
}

// Additional trait implementations for types re-exported from flow_oxc_str
use std::ops::Index;

impl ContentEq for Str<'_> {
    #[inline]
    fn content_eq(&self, other: &Self) -> bool {
        self == other
    }
}

impl ContentEq for JSStr<'_> {
    #[inline]
    fn content_eq(&self, other: &Self) -> bool {
        self == other
    }
}

impl ContentEq for Ident<'_> {
    #[inline]
    fn content_eq(&self, other: &Self) -> bool {
        self == other
    }
}

impl Index<Span> for CompactStr {
    type Output = str;

    fn index(&self, index: Span) -> &Self::Output {
        &self.as_str()[index.start as usize..index.end as usize]
    }
}
