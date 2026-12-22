// @lint-ignore-every LICENSELINT
//! Source positions and related helper functions.
//!
//! <https://doc.rust-lang.org/beta/nightly-rustc/rustc_span>

// `#[ast]` macro and generated code refer to this crate's items as `::flow_oxc_span::...`,
// so they work in other crates. This makes those paths work in this crate too.
extern crate self as flow_oxc_span;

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
    mod derive_clone_in;
    mod derive_content_eq;
    mod derive_dummy;
    #[cfg(feature = "serialize")]
    mod derive_estree;
}
