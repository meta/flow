// @lint-ignore-every LICENSELINT
use indexmap::IndexMap;
use indexmap::IndexSet;
use rustc_hash::FxBuildHasher;

pub mod dense;
pub mod disjoint_set;
pub mod ordered_map;

pub use dense::CowRadixTree;
pub use dense::DenseBitSet;
pub use disjoint_set::DisjointSet;
pub use ordered_map::OrderedMap;

/// `IndexMap` keyed with the fast `FxHasher` (rustc-hash) instead of the default SipHash.
pub type FxIndexMap<K, V> = IndexMap<K, V, FxBuildHasher>;
/// `IndexSet` keyed with the fast `FxHasher` (rustc-hash) instead of the default SipHash.
pub type FxIndexSet<T> = IndexSet<T, FxBuildHasher>;
/// `IndexMap` keyed by [`flow_oxc_str::Ident`], reusing its precomputed hash.
pub type IdentIndexMap<'a, V> =
    IndexMap<flow_oxc_str::Ident<'a>, V, flow_oxc_str::IdentBuildHasher>;
