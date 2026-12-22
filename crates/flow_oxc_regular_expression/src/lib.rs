// @lint-ignore-every LICENSELINT
#![expect(clippy::missing_errors_doc)]

mod ast_impl;
mod diagnostics;
mod options;
mod parser;
mod surrogate_pair;

mod generated {
    #[cfg(debug_assertions)]
    mod assert_layouts;
    mod derive_clone_in;
    mod derive_content_eq;
}

pub mod ast;
pub use crate::ast_impl::support::RegexUnsupportedFlags;
pub use crate::ast_impl::support::RegexUnsupportedPatterns;
pub use crate::ast_impl::support::has_unsupported_regular_expression_flags;
pub use crate::ast_impl::support::has_unsupported_regular_expression_pattern;
pub use crate::ast_impl::visit;
pub use crate::options::Options;
pub use crate::parser::ConstructorParser;
pub use crate::parser::LiteralParser;
