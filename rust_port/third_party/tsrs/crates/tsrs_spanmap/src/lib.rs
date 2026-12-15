// Go `internal/spanmap`: the map between a content mapper's virtual text and the original text it was produced
// from (notes/contentmappers.md). types_generated.rs (Go types_generated.go) has the span map's value types,
// generated from the content mapper schema by tools/gen-contentmapper/gen.mjs.

mod spanmap;
mod types_generated;

pub use spanmap::*;
pub use types_generated::*;
