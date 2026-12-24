/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Minimal `JsonSchema` derive macro for Flow's vendored Oxc crates.
//!
//! Oxc's linter config and rule option types derive `JsonSchema` using
//! `oxc-schemars 0.9` (a fork of `schemars 0.8`), which is not used at runtime
//! by `oxlint`. This shim lets upstream rule option definitions compile
//! unmodified without pulling in `oxc-schemars`.

use proc_macro::TokenStream;
use quote::quote;
use syn::DeriveInput;
use syn::parse_macro_input;

#[proc_macro_derive(JsonSchema, attributes(schemars, serde, validate))]
pub fn derive_json_schema(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let ident = &input.ident;
    let name = ident.to_string();
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    TokenStream::from(quote! {
        impl #impl_generics ::flow_oxc_schemars::JsonSchema for #ident #ty_generics #where_clause {
            fn schema_name() -> ::std::string::String {
                ::std::string::String::from(#name)
            }

            fn json_schema(
                _gen: &mut ::flow_oxc_schemars::SchemaGenerator,
            ) -> ::flow_oxc_schemars::schema::Schema {
                ::flow_oxc_schemars::schema::Schema::Object(
                    ::flow_oxc_schemars::schema::SchemaObject::default(),
                )
            }
        }
    })
}
