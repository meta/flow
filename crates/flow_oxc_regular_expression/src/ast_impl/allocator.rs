// @lint-ignore-every LICENSELINT
use flow_oxc_allocator::Allocator;
use flow_oxc_allocator::CloneIn;
use flow_oxc_allocator::CloneInSemanticIds;

use crate::ast::Modifier;

impl<'alloc> CloneIn<'alloc> for Modifier {
    type Cloned = Self;

    fn clone_in_impl(
        &self,
        _with_semantic_ids: CloneInSemanticIds,
        _: &'alloc Allocator,
    ) -> Self::Cloned {
        *self
    }
}
