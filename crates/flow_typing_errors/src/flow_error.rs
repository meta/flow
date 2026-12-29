/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::reason::Reason;
use flow_common_errors::error_codes::ErrorCode;
use flow_common_errors::error_utils::ErrorKind;
use flow_data_structure_wrapper::ord_set::ConsumingIter;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_data_structure_wrapper::ord_set::Iter as OrdSetIter;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_parser::loc_sig::LocSig;

use super::error_message::ErrorMessage;
use super::error_message::TypeOrTypeDesc;

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize
)]
pub struct FlowError<L: Dupe + PartialEq + Eq + PartialOrd + Ord> {
    pub loc: Option<L>,
    pub msg: ErrorMessage<L>,
    pub source_file: FileKey,
}

impl<L: Dupe + PartialEq + Eq + PartialOrd + Ord> FlowError<L> {
    pub fn loc_of_error(&self) -> Option<&L> {
        self.loc.as_ref()
    }

    pub fn msg_of_error(&self) -> &ErrorMessage<L> {
        &self.msg
    }

    pub fn code_of_error(&self) -> Option<ErrorCode> {
        self.msg.error_code_of_message()
    }

    pub fn source_file(&self) -> &FileKey {
        &self.source_file
    }

    pub fn kind_of_error(&self) -> ErrorKind {
        self.msg.kind_of_msg()
    }

    pub fn map_loc_of_error<F, M>(f: F, error: FlowError<L>) -> FlowError<M>
    where
        F: Fn(L) -> M + Copy,
        L: Clone,
        M: Clone + Dupe + PartialEq + Eq + PartialOrd + Ord,
    {
        FlowError {
            loc: error.loc.map(f),
            msg: ErrorMessage::map_loc_of_error_message(f, error.msg),
            source_file: error.source_file,
        }
    }

    /// Maps the types of `error`.
    pub fn map_types_of_error<FT>(map_type: &FT, error: FlowError<L>) -> FlowError<L>
    where
        FT: Fn(TypeOrTypeDesc) -> TypeOrTypeDesc,
        L: Clone,
    {
        FlowError {
            loc: error.loc,
            msg: ErrorMessage::map_error_message(|loc| loc, map_type, error.msg),
            source_file: error.source_file,
        }
    }
}

pub fn error_of_msg<L>(source_file: FileKey, msg: ErrorMessage<L>) -> FlowError<L>
where
    L: Clone + Dupe + PartialEq + Eq + PartialOrd + Ord,
{
    let loc = msg.loc_of_msg();
    FlowError {
        loc,
        msg,
        source_file,
    }
}

// Decide reason order based on UB's flavor and blamability.
// If the order is unchanged, maintain reference equality.
pub fn ordered_reasons(
    reasons: (Reason, Reason),
    is_lib: impl Fn(&FileKey) -> bool,
) -> (Reason, Reason) {
    let is_blamable = |reason: &Reason| {
        *reason.loc() != ALoc::none() && !reason.loc().source().is_some_and(&is_lib)
    };
    let (rl, ru) = reasons;
    if is_blamable(&ru) && !is_blamable(&rl) {
        (ru, rl)
    } else {
        (rl, ru)
    }
}

#[derive(Debug, Clone, Dupe)]
pub struct ErrorSet {
    set: FlowOrdSet<FlowError<ALoc>>,
    version: u64,
}

impl PartialEq for ErrorSet {
    fn eq(&self, other: &Self) -> bool {
        self.set == other.set
    }
}

fn next_error_set_version() -> u64 {
    static NEXT_TID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    thread_local! {
        static NEXT_VERSION: std::cell::Cell<u64> = std::cell::Cell::new(
            (NEXT_TID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) << 40) | 1
        );
    }
    NEXT_VERSION.with(|v| {
        let cur = v.get();
        let next = cur.wrapping_add(1);
        v.set(if next == 0 { 1 } else { next });
        cur
    })
}

impl serde::Serialize for ErrorSet {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.elements().serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for ErrorSet {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let errors = Vec::<FlowError<ALoc>>::deserialize(deserializer)?;
        Ok(errors.into_iter().collect())
    }
}

impl Default for ErrorSet {
    fn default() -> Self {
        Self::new()
    }
}

impl ErrorSet {
    pub fn new() -> Self {
        thread_local! {
            static CACHED: FlowOrdSet<FlowError<ALoc>> = FlowOrdSet::new();
        }
        Self {
            set: CACHED.with(|c| c.clone()),
            version: 0,
        }
    }

    pub fn empty() -> Self {
        Self::new()
    }

    pub fn singleton(error: FlowError<ALoc>) -> Self {
        let mut set = Self::new();
        set.add(error);
        set
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    pub fn len(&self) -> usize {
        self.set.len()
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn bump_version(&mut self) {
        self.version = next_error_set_version();
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        self.set.ptr_eq(&other.set)
    }

    pub fn add(&mut self, error: FlowError<ALoc>) {
        self.set.insert(error);
        self.version = next_error_set_version();
    }

    pub fn mem(&self, error: &FlowError<ALoc>) -> bool {
        self.set.contains(error)
    }

    pub fn remove(&mut self, error: &FlowError<ALoc>) {
        self.set.remove(error);
        self.version = next_error_set_version();
    }

    pub fn union(&self, other: &Self) -> Self {
        if other.set.is_empty() {
            return self.dupe();
        }
        if self.set.is_empty() {
            if self.version == 0 {
                return other.dupe();
            }
            return Self {
                set: other.set.dupe(),
                version: next_error_set_version(),
            };
        }
        if self.set.ptr_eq(&other.set) {
            return self.dupe();
        }
        Self {
            set: self
                .set
                .dupe()
                .into_inner()
                .union(other.set.dupe().into_inner())
                .into(),
            version: next_error_set_version(),
        }
    }

    pub fn union_mut(&mut self, other: Self) {
        if other.set.is_empty() {
            return;
        }
        for error in other.set {
            self.set.insert(error);
        }
        self.version = next_error_set_version();
    }

    pub fn inter(&self, other: &Self) -> Self {
        Self {
            set: self
                .set
                .dupe()
                .into_inner()
                .intersection(other.set.dupe().into_inner())
                .into(),
            version: next_error_set_version(),
        }
    }

    pub fn diff(&self, other: &Self) -> Self {
        Self {
            set: self
                .set
                .dupe()
                .into_inner()
                .relative_complement(other.set.dupe().into_inner())
                .into(),
            version: next_error_set_version(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &FlowError<ALoc>> {
        self.set.iter()
    }

    pub fn fold<A, F>(self, init: A, f: F) -> A
    where
        F: FnMut(A, FlowError<ALoc>) -> A,
    {
        self.set.into_iter().fold(init, f)
    }

    pub fn for_all<F>(&self, f: F) -> bool
    where
        F: Fn(&FlowError<ALoc>) -> bool,
    {
        self.set.iter().all(f)
    }

    pub fn exists<F>(&self, f: F) -> bool
    where
        F: Fn(&FlowError<ALoc>) -> bool,
    {
        self.set.iter().any(f)
    }

    pub fn filter<F>(self, f: F) -> Self
    where
        F: Fn(&FlowError<ALoc>) -> bool,
    {
        // Collecting allocates a new set, even an empty one.
        if self.set.is_empty() {
            return self;
        }
        Self {
            set: self.set.into_iter().filter(|e| f(e)).collect(),
            version: next_error_set_version(),
        }
    }

    pub fn filter_ref<F>(&self, f: F) -> Self
    where
        F: Fn(&FlowError<ALoc>) -> bool,
    {
        Self {
            set: self.set.iter().filter(|e| f(e)).cloned().collect(),
            version: next_error_set_version(),
        }
    }

    pub fn partition<F>(self, f: F) -> (Self, Self)
    where
        F: Fn(&FlowError<ALoc>) -> bool,
    {
        let (yes, no): (Vec<_>, Vec<_>) = self.set.into_iter().partition(|e| f(e));
        (yes.into_iter().collect(), no.into_iter().collect())
    }

    pub fn map<F>(self, f: F) -> Self
    where
        F: FnMut(FlowError<ALoc>) -> FlowError<ALoc>,
    {
        Self {
            set: self.set.into_iter().map(f).collect(),
            version: next_error_set_version(),
        }
    }

    pub fn elements(&self) -> Vec<FlowError<ALoc>> {
        self.set.iter().cloned().collect()
    }

    pub fn is_lint_only_errorset(&self) -> bool {
        self.set.iter().all(|e| e.msg.defered_in_speculation())
    }

    pub fn into_inner(self) -> FlowOrdSet<FlowError<ALoc>> {
        self.set
    }
}

impl FromIterator<FlowError<ALoc>> for ErrorSet {
    fn from_iter<I: IntoIterator<Item = FlowError<ALoc>>>(iter: I) -> Self {
        let set: FlowOrdSet<FlowError<ALoc>> = iter.into_iter().collect();
        let version = if set.is_empty() {
            0
        } else {
            next_error_set_version()
        };
        Self { set, version }
    }
}

impl IntoIterator for ErrorSet {
    type Item = FlowError<ALoc>;
    type IntoIter = ConsumingIter<FlowError<ALoc>>;

    fn into_iter(self) -> Self::IntoIter {
        self.set.into_iter()
    }
}

impl<'a> IntoIterator for &'a ErrorSet {
    type Item = &'a FlowError<ALoc>;
    type IntoIter = OrdSetIter<'a, FlowError<ALoc>>;

    fn into_iter(self) -> Self::IntoIter {
        self.set.iter()
    }
}

impl Extend<FlowError<ALoc>> for ErrorSet {
    fn extend<I: IntoIterator<Item = FlowError<ALoc>>>(&mut self, iter: I) {
        for error in iter {
            self.add(error);
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConcreteErrorSet(FlowOrdSet<FlowError<Loc>>);

impl Dupe for ConcreteErrorSet {}

impl Default for ConcreteErrorSet {
    fn default() -> Self {
        Self::new()
    }
}

impl ConcreteErrorSet {
    pub fn new() -> Self {
        thread_local! {
            static CACHED: FlowOrdSet<FlowError<Loc>> = FlowOrdSet::new();
        }
        Self(CACHED.with(|c| c.clone()))
    }

    pub fn empty() -> Self {
        Self::new()
    }

    pub fn singleton(error: FlowError<Loc>) -> Self {
        let mut set = Self::new();
        set.0.insert(error);
        set
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn add(&mut self, error: FlowError<Loc>) {
        self.0.insert(error);
    }

    pub fn mem(&self, error: &FlowError<Loc>) -> bool {
        self.0.contains(error)
    }

    pub fn remove(&mut self, error: &FlowError<Loc>) {
        self.0.remove(error);
    }

    pub fn union(&self, other: &Self) -> Self {
        if self.0.is_empty() {
            return other.dupe();
        }
        if other.0.is_empty() {
            return self.dupe();
        }
        if self.0.ptr_eq(&other.0) {
            return self.dupe();
        }
        Self(
            self.0
                .dupe()
                .into_inner()
                .union(other.0.dupe().into_inner())
                .into(),
        )
    }

    pub fn union_mut(&mut self, other: Self) {
        for error in other.0 {
            self.0.insert(error);
        }
    }

    pub fn inter(&self, other: &Self) -> Self {
        Self(
            self.0
                .dupe()
                .into_inner()
                .intersection(other.0.dupe().into_inner())
                .into(),
        )
    }

    pub fn diff(&self, other: &Self) -> Self {
        Self(
            self.0
                .dupe()
                .into_inner()
                .relative_complement(other.0.dupe().into_inner())
                .into(),
        )
    }

    pub fn iter(&self) -> impl Iterator<Item = &FlowError<Loc>> {
        self.0.iter()
    }

    pub fn fold<A, F>(self, init: A, f: F) -> A
    where
        F: FnMut(A, FlowError<Loc>) -> A,
    {
        self.0.into_iter().fold(init, f)
    }

    pub fn for_all<F>(&self, f: F) -> bool
    where
        F: Fn(&FlowError<Loc>) -> bool,
    {
        self.0.iter().all(f)
    }

    pub fn exists<F>(&self, f: F) -> bool
    where
        F: Fn(&FlowError<Loc>) -> bool,
    {
        self.0.iter().any(f)
    }

    pub fn filter<F>(self, f: F) -> Self
    where
        F: Fn(&FlowError<Loc>) -> bool,
    {
        Self(self.0.into_iter().filter(|e| f(e)).collect())
    }

    pub fn filter_ref<F>(&self, f: F) -> Self
    where
        F: Fn(&FlowError<Loc>) -> bool,
    {
        Self(self.0.iter().filter(|e| f(e)).cloned().collect())
    }

    pub fn partition<F>(self, f: F) -> (Self, Self)
    where
        F: Fn(&FlowError<Loc>) -> bool,
    {
        let (yes, no): (Vec<_>, Vec<_>) = self.0.into_iter().partition(|e| f(e));
        (yes.into_iter().collect(), no.into_iter().collect())
    }

    pub fn map<F>(self, f: F) -> Self
    where
        F: Fn(FlowError<Loc>) -> FlowError<Loc>,
    {
        Self(self.0.into_iter().map(f).collect())
    }

    pub fn elements(&self) -> Vec<FlowError<Loc>> {
        self.0.iter().cloned().collect()
    }

    pub fn into_inner(self) -> FlowOrdSet<FlowError<Loc>> {
        self.0
    }
}

impl FromIterator<FlowError<Loc>> for ConcreteErrorSet {
    fn from_iter<I: IntoIterator<Item = FlowError<Loc>>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl IntoIterator for ConcreteErrorSet {
    type Item = FlowError<Loc>;
    type IntoIter = ConsumingIter<FlowError<Loc>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a ConcreteErrorSet {
    type Item = &'a FlowError<Loc>;
    type IntoIter = OrdSetIter<'a, FlowError<Loc>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl Extend<FlowError<Loc>> for ConcreteErrorSet {
    fn extend<I: IntoIterator<Item = FlowError<Loc>>>(&mut self, iter: I) {
        for error in iter {
            self.add(error);
        }
    }
}
