// @lint-ignore-every LICENSELINT
// Auto-generated code, DO NOT EDIT DIRECTLY!
// To edit this generated file you have to edit `tasks/ast_tools/src/main.rs`.

use proc_macro2::TokenStream;
use quote::quote;

pub fn get_trait_crate_and_generics(trait_name: &str) -> Option<(TokenStream, TokenStream)> {
    let res = match trait_name {
        "CloneIn" => (quote!(::flow_oxc_allocator::CloneIn), quote!(< 'static >)),
        "Dummy" => (quote!(::flow_oxc_allocator::Dummy), quote!(< 'static >)),
        "TakeIn" => (quote!(::flow_oxc_allocator::TakeIn), quote!(< 'static >)),
        "ReplaceWith" => (
            quote!(::flow_oxc_allocator::ReplaceWith),
            quote!(< 'static >),
        ),
        "GetAddress" => (quote!(::flow_oxc_allocator::GetAddress), TokenStream::new()),
        "UnstableAddress" => (
            quote!(::flow_oxc_allocator::UnstableAddress),
            TokenStream::new(),
        ),
        "GetNodeId" => (quote!(::flow_oxc_syntax::GetNodeId), TokenStream::new()),
        "GetSpan" => (quote!(::flow_oxc_span::GetSpan), TokenStream::new()),
        "GetSpanMut" => (quote!(::flow_oxc_span::GetSpanMut), TokenStream::new()),
        "ContentEq" => (quote!(::flow_oxc_span::ContentEq), TokenStream::new()),
        "ESTree" => (quote!(::flow_oxc_estree::ESTree), TokenStream::new()),
        _ => return None,
    };
    Some(res)
}
