/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Codegen binary: reads the node schema and prints generated code to stdout.
//!
//! ## JS deserializer (default)
//!
//! Generates `FlowParserNodeDeserializers.js`:
//!
//! ```sh
//! buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen > \
//!     fbcode/flow/packages/flow-parser/oxidized-src/FlowParserNodeDeserializers.js
//! ```
//!
//! ## Rust serializer dispatch (`--rust`)
//!
//! Generates `serializer_dispatch.rs`:
//!
//! ```sh
//! buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- --rust > \
//!     fbcode/flow/rust_port/crates/flow_parser_wasm/src/serializer_dispatch.rs
//! ```
//!
//! ## ESTree visitor keys (`--estree-visitor-keys`)
//!
//! Generates `ESTreeVisitorKeys.js` for `flow-parser`:
//!
//! ```sh
//! buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- \
//!     --estree-visitor-keys > \
//!     fbcode/flow/packages/flow-parser/oxidized-src/generated/ESTreeVisitorKeys.js
//! ```
//!
//! ## ESTree visitor keys Flow companion (`--estree-visitor-keys-flow`)
//!
//! Generates `ESTreeVisitorKeys.js.flow` — the Flow type companion for the
//! corresponding `.js` artifact. This is a fixed file (no schema content),
//! emitted via codegen so regen.sh covers both halves of the deliverable:
//!
//! ```sh
//! buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- \
//!     --estree-visitor-keys-flow > \
//!     fbcode/flow/packages/flow-parser/oxidized-src/generated/ESTreeVisitorKeys.js.flow
//! ```
//!
//! ## ESTree Flow types (`--check-estree-types`)
//!
//! Validates the Flow-owned `flow-estree/src/types.js` against the serializer
//! schema. Run from the `fbsource` root so the default path resolves;
//! alternatively set `FLOW_ESTREE_TYPES_JS` to an absolute path:
//!
//! ```sh
//! buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- \
//!     --check-estree-types
//! ```
//!
//! ## ESTree predicates (`--estree-predicates`)
//!
//! Generates `generated/predicates.js` for the flow-estree package.
//! Mirrors upstream `hermes-estree/src/generated/predicates.js`:
//!
//! ```sh
//! buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- \
//!     --estree-predicates > \
//!     fbcode/flow/packages/flow-estree/src/generated/predicates.js
//! ```
//!
//! ## ESTree selector types (`--estree-selectors`)
//!
//! Generates the minimal `generated/HermesESTreeSelectorTypes.js.flow` used to
//! type-check flow-estree's sources. The package build generates the complete
//! declaration directly into dist, matching upstream's two-stage build:
//!
//! ```sh
//! buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- \
//!     --estree-selectors > \
//!     fbcode/flow/packages/flow-estree/src/generated/HermesESTreeSelectorTypes.js.flow
//! ```

use std::str::FromStr;

use flow_parser_wasm::node_kinds::DispatchType;
use flow_parser_wasm::node_kinds::NodeDef;
use flow_parser_wasm::node_kinds::PropType;
use flow_parser_wasm::node_kinds::SCHEMA;
use flow_parser_wasm::node_kinds::SERIALIZE_SCHEMA;
use flow_parser_wasm::node_kinds::SerializeBody;
use flow_parser_wasm::node_kinds::SerializeMapping;
use proc_macro2::TokenStream;
use quote::format_ident;
use quote::quote;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--rust") {
        generate_rust();
    } else if args.iter().any(|a| a == "--estree-visitor-keys-flow") {
        generate_estree_visitor_keys_flow();
    } else if args.iter().any(|a| a == "--estree-visitor-keys") {
        generate_estree_visitor_keys();
    } else if args.iter().any(|a| a == "--check-estree-types") {
        check_estree_types();
    } else if args.iter().any(|a| a == "--estree-predicates") {
        generate_estree_predicates();
    } else if args.iter().any(|a| a == "--estree-selectors") {
        generate_estree_selectors();
    } else {
        generate_js();
    }
}

// ---------------------------------------------------------------------------
// JS codegen
// ---------------------------------------------------------------------------

fn generate_js() {
    print!(
        "\
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @noflow
 * @format
 * \x40generated
 */

/*
 * !!! GENERATED FILE !!!
 *
 * Any manual changes to this file will be overwritten.
 * To regenerate: buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen
 */

// lint directives to let us do some basic validation of generated files
/* eslint no-undef: 'error', no-unused-vars: ['error', {{vars: \"local\"}}], no-redeclare: 'error' */

'use strict';

module.exports = [\n"
    );

    for (i, def) in SCHEMA.iter().enumerate() {
        if i > 0 {
            println!();
        }
        if def.custom_emit {
            print_custom_deserializer(def);
        } else {
            print_mechanical_deserializer(def);
        }
    }

    println!("];");
}

/// Emit the JS property name for a schema property.
/// Most names are used as-is; `await` is a JS keyword but is valid as an
/// object literal key in ES5+ strict mode, so it doesn't need quoting.
fn js_prop_name(name: &str) -> &str {
    name
}

/// Return the JS deserializer method call for a property type.
fn deserialize_call(ty: PropType) -> &'static str {
    match ty {
        PropType::Node => "this.deserializeNode()",
        PropType::NodeList => "this.deserializeNodeList()",
        PropType::String => "this.deserializeString()",
        PropType::Boolean => "this.deserializeBoolean()",
        PropType::Number => "this.deserializeNumber()",
        PropType::OptionalNode => "this.deserializeNode()",
        PropType::TrueBoolean => "this.deserializeBoolean()",
        PropType::NonEmptyNodeList => "this.deserializeNodeList()",
        PropType::MaybeString => "this.deserializeString()",
        PropType::MaybeNode => "this.deserializeNode()",
        PropType::MaybeBoolean => "this.deserializeBoolean()",
        PropType::CommentList => "this.deserializeComments()",
    }
}

fn print_property(indent: &str, prop_name: &str, prop_ty: PropType) {
    match prop_ty {
        PropType::OptionalNode => {
            println!("{indent}{{");
            println!("{indent}  const value = this.deserializeNode();");
            println!("{indent}  if (value != null) node['{prop_name}'] = value;");
            println!("{indent}}}");
        }
        PropType::TrueBoolean => {
            println!("{indent}if (this.deserializeBoolean()) node['{prop_name}'] = true;");
        }
        PropType::NonEmptyNodeList => {
            println!("{indent}{{");
            println!("{indent}  const value = this.deserializeNodeList();");
            println!("{indent}  if (value.length > 0) node['{prop_name}'] = value;");
            println!("{indent}}}");
        }
        PropType::MaybeString => {
            println!("{indent}{{");
            println!("{indent}  const value = this.deserializeString();");
            println!("{indent}  if (value != null) node['{prop_name}'] = value;");
            println!("{indent}}}");
        }
        PropType::MaybeNode => {
            println!("{indent}if (this.deserializeBoolean()) {{");
            println!("{indent}  node['{prop_name}'] = this.deserializeNode();");
            println!("{indent}}}");
        }
        PropType::MaybeBoolean => {
            println!("{indent}if (this.deserializeBoolean()) {{");
            println!("{indent}  node['{prop_name}'] = this.deserializeBoolean();");
            println!("{indent}}}");
        }
        _ => println!(
            "{indent}node.{} = {};",
            js_prop_name(prop_name),
            deserialize_call(prop_ty)
        ),
    }
}

fn is_conditional_property(prop_ty: PropType) -> bool {
    matches!(
        prop_ty,
        PropType::OptionalNode
            | PropType::TrueBoolean
            | PropType::NonEmptyNodeList
            | PropType::MaybeString
            | PropType::MaybeNode
            | PropType::MaybeBoolean
    )
}

fn print_mechanical_deserializer(def: &NodeDef) {
    println!("  // {}: {}", def.kind_id, def.name);
    println!("  function () {{");
    let has_conditional_properties = def
        .extra_pre_props
        .iter()
        .chain(def.properties.iter())
        .chain(def.extra_post_props.iter())
        .any(|(_, prop_ty)| is_conditional_property(*prop_ty));
    if !has_conditional_properties {
        println!("    return {{");
        println!("      type: '{}',", def.estree_type);
        println!("      loc: this.addEmptyLoc(),");
        for (prop_name, prop_ty) in def.extra_pre_props {
            println!(
                "      {}: {},",
                js_prop_name(prop_name),
                deserialize_call(*prop_ty)
            );
        }
        if def.nested_object_props.is_empty() {
            for (prop_name, prop_ty) in def.properties {
                println!(
                    "      {}: {},",
                    js_prop_name(prop_name),
                    deserialize_call(*prop_ty)
                );
            }
        } else {
            for (prop_name, prop_ty) in def.properties {
                if def.nested_object_props.contains(prop_name) {
                    continue;
                }
                println!(
                    "      {}: {},",
                    js_prop_name(prop_name),
                    deserialize_call(*prop_ty)
                );
            }
            println!("      value: {{");
            for (prop_name, prop_ty) in def.properties {
                if !def.nested_object_props.contains(prop_name) {
                    continue;
                }
                println!(
                    "        {}: {},",
                    js_prop_name(prop_name),
                    deserialize_call(*prop_ty)
                );
            }
            println!("      }},");
        }
        for (prop_name, prop_ty) in def.extra_post_props {
            println!(
                "      {}: {},",
                js_prop_name(prop_name),
                deserialize_call(*prop_ty)
            );
        }
        println!("    }};");
        println!("  }},");
        return;
    }

    println!("    const node = {{");
    // The JS `type` field is the ESTree node type. It usually matches the
    // NodeKind name, but can be overridden via `as "EsTreeName"` in the
    // schema for nodes that share an ESTree type (different binary shapes
    // routed to the same ESTree node, e.g. DeclareComponent).
    println!("      type: '{}',", def.estree_type);
    println!("      loc: this.addEmptyLoc(),");
    println!("    }};");

    for (prop_name, prop_ty) in def.extra_pre_props {
        print_property("    ", prop_name, *prop_ty);
    }

    if def.nested_object_props.is_empty() {
        for (prop_name, prop_ty) in def.properties {
            print_property("    ", prop_name, *prop_ty);
        }
    } else {
        for (prop_name, prop_ty) in def.properties {
            if def.nested_object_props.contains(prop_name) {
                continue;
            }
            print_property("    ", prop_name, *prop_ty);
        }
        println!("    node.value = {{");
        for (prop_name, prop_ty) in def.properties {
            if !def.nested_object_props.contains(prop_name) {
                continue;
            }
            println!(
                "      {}: {},",
                js_prop_name(prop_name),
                deserialize_call(*prop_ty)
            );
        }
        println!("    }};");
    }

    for (prop_name, prop_ty) in def.extra_post_props {
        print_property("    ", prop_name, *prop_ty);
    }

    println!("    return node;");
    println!("  }},");
}

/// Custom emission for nodes whose JS shape can't be expressed via the
/// mechanical schema. Currently used for nodes that need host-language
/// value construction (BigInt / RegExp) that the wire can't carry.
fn print_custom_deserializer(def: &NodeDef) {
    match def.name {
        "Literal" => print_literal_deserializer(def),
        "BigIntLiteralTypeAnnotation" => print_bigint_literal_type_annotation_deserializer(def),
        "BabelDirectiveLiteral" => print_babel_string_with_extra_deserializer(def, true),
        "BabelStringLiteral" => print_babel_string_with_extra_deserializer(def, false),
        "BabelNumericLiteral" => print_babel_number_with_extra_deserializer(def),
        "BabelBigIntLiteral" => print_babel_string_with_extra_deserializer(def, false),
        "BabelRegExpLiteral" => print_babel_regexp_deserializer(def),
        "BabelStringLiteralTypeAnnotation" => {
            print_babel_string_with_extra_deserializer(def, false)
        }
        "BabelNumberLiteralTypeAnnotation" => print_babel_number_with_extra_deserializer(def),
        "BabelBigIntLiteralTypeAnnotation" => print_babel_bigint_type_deserializer(def),
        "BabelJSXText" => print_babel_string_with_extra_deserializer(def, false),
        "BabelEnumRuntime" => print_babel_enum_runtime_deserializer(def),
        other => panic!("custom_emit set for {}, but no handler defined", other),
    }
}

fn print_babel_string_with_extra_deserializer(def: &NodeDef, separate_raw_value: bool) {
    println!("  // {}: {}", def.kind_id, def.name);
    println!("  function () {{");
    println!("    const loc = this.addEmptyLoc();");
    println!("    const value = this.deserializeString();");
    if separate_raw_value {
        println!("    const rawValue = this.deserializeString();");
    } else {
        println!("    const rawValue = value;");
    }
    println!("    const raw = this.deserializeString();");
    println!(
        "    return {{type: '{}', loc, value, extra: {{rawValue, raw}}}};",
        def.estree_type
    );
    println!("  }},");
}

fn print_babel_number_with_extra_deserializer(def: &NodeDef) {
    println!("  // {}: {}", def.kind_id, def.name);
    println!("  function () {{");
    println!("    const loc = this.addEmptyLoc();");
    println!("    const value = this.deserializeNumber();");
    println!("    const raw = this.deserializeString();");
    println!(
        "    return {{type: '{}', loc, value, extra: {{rawValue: value, raw}}}};",
        def.estree_type
    );
    println!("  }},");
}

fn print_babel_bigint_type_deserializer(def: &NodeDef) {
    println!("  // {}: {}", def.kind_id, def.name);
    println!("  function () {{");
    println!("    const loc = this.addEmptyLoc();");
    println!("    const bigint = this.deserializeString();");
    println!("    const raw = this.deserializeString();");
    println!("    let value = null;");
    println!("    if (bigint != null && typeof BigInt === 'function') {{");
    println!("      try {{");
    println!("        value = BigInt(bigint);");
    println!("      }} catch (error) {{");
    println!("        value = null;");
    println!("      }}");
    println!("    }}");
    println!(
        "    return {{type: '{}', loc, value, extra: {{rawValue: bigint, raw}}}};",
        def.estree_type
    );
    println!("  }},");
}

fn print_babel_enum_runtime_deserializer(def: &NodeDef) {
    println!("  // {}: {}", def.kind_id, def.name);
    println!("  function () {{");
    println!("    this.addEmptyLoc();");
    println!("    return this.deserializeEnumRuntime();");
    println!("  }},");
}

fn print_babel_regexp_deserializer(def: &NodeDef) {
    println!("  // {}: {}", def.kind_id, def.name);
    println!("  function () {{");
    println!("    const loc = this.addEmptyLoc();");
    println!("    const raw = this.deserializeString();");
    println!("    const pattern = this.deserializeString();");
    println!("    const flags = this.deserializeString();");
    println!(
        "    return {{type: '{}', loc, extra: {{raw}}, pattern, flags}};",
        def.estree_type
    );
    println!("  }},");
}

fn print_bigint_literal_type_annotation_deserializer(def: &NodeDef) {
    println!("  // {}: {}", def.kind_id, def.name);
    println!("  // Custom encoding: BigInt value constructed inline at deserialize time");
    println!("  function () {{");
    println!("    const loc = this.addEmptyLoc();");
    // The wire reserves a Node slot for `value` to keep the layout uniform
    // with the other LiteralTypeAnnotation kinds (which carry a literal
    // value); the slot is always a null Node placeholder for BigInt
    // because the binary wire only carries primitive scalar slots. Discard it
    // and construct the host BigInt value from `bigint` below.
    println!("    this.deserializeNode();");
    println!("    const raw = this.deserializeString();");
    println!("    const bigint = this.deserializeString();");
    // Mirror upstream Hermes' HermesToESTreeAdapter.mapBigIntLiteralTypeAnnotation
    // (lines 178-183): coerce the cleaned numeric string to a host BigInt.
    // BigInt() throws on syntactically-invalid strings (e.g. fixtures
    // that exercise `1.0n`, `.1n`, `0e0n` — the OCaml parser emits these
    // with the cleaned `bigint` field even though they're invalid). Mirror
    // the Literal handling above: swallow with null so the AST shape
    // stays consistent.
    println!("    let value = null;");
    println!("    if (bigint != null && typeof BigInt === 'function') {{");
    println!("      try {{");
    println!("        value = BigInt(bigint);");
    println!("      }} catch (e) {{");
    println!("        value = null;");
    println!("      }}");
    println!("    }}");
    println!(
        "    return {{type: '{}', loc, value, raw, bigint}};",
        def.estree_type
    );
    println!("  }},");
}

fn print_literal_deserializer(def: &NodeDef) {
    println!("  // {}: {}", def.kind_id, def.name);
    println!("  // Custom encoding: valueKind discriminant + type-specific data");
    println!("  function () {{");
    println!("    const loc = this.addEmptyLoc();");
    println!("    // 0=null, 1=boolean, 2=number, 3=string");
    println!("    const valueKind = this.next();");
    println!("    let value = null;");
    println!("    if (valueKind === 1) value = this.deserializeBoolean();");
    println!("    else if (valueKind === 2) value = this.deserializeNumber();");
    println!("    else if (valueKind === 3) value = this.deserializeString();");
    println!("    const literalType = this.deserializeString();");
    println!("    const raw = this.deserializeString();");
    println!("    const bigint = this.deserializeString();");
    println!("    const regexPattern = this.deserializeString();");
    println!("    const regexFlags = this.deserializeString();");
    // Mirror upstream Hermes' HermesToESTreeAdapter.{mapBigIntLiteral,
    // mapRegExpLiteral}: construct the host BigInt / RegExp value here at
    // deserialization time. The binary wire carries their primitive source
    // fields, and the decoder constructs the JS-host values without a
    // post-deserialization walker. `new RegExp` may throw on invalid
    // flags — swallow with null per upstream Hermes
    // (HermesToESTreeAdapter.mapRegExpLiteral lines 161-166).
    println!("    const node = {{type: 'Literal', loc, value, raw, literalType}};");
    println!("    if (bigint != null) {{");
    println!("      node.bigint = bigint;");
    // BigInt() throws on syntactically-invalid strings (e.g. fixtures
    // that exercise `1.0n`, `.1n`, `0e0n` — the OCaml parser emits these
    // with the cleaned `bigint` field even though they're invalid). Match
    // the RegExp pattern below: swallow with null so the public AST
    // shape stays consistent.
    println!("      try {{");
    println!("        node.value = typeof BigInt === 'function' ? BigInt(bigint) : null;");
    println!("      }} catch (e) {{");
    println!("        node.value = null;");
    println!("      }}");
    println!("    }}");
    println!("    if (regexPattern != null) {{");
    println!("      const flags = regexFlags ?? '';");
    println!("      node.regex = {{pattern: regexPattern, flags}};");
    println!("      try {{");
    println!("        node.value = new RegExp(regexPattern, flags);");
    println!("      }} catch (e) {{");
    println!("        node.value = null;");
    println!("      }}");
    println!("    }}");
    println!("    return node;");
    println!("  }},");
}

// ---------------------------------------------------------------------------
// Rust codegen
// ---------------------------------------------------------------------------

fn generate_rust() {
    let header = format!(
        "/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// @{tag}
//
// !!! GENERATED FILE !!!
//
// Any manual changes to this file will be overwritten.
// To regenerate:
//   buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- --rust > \\
//     fbcode/flow/rust_port/crates/flow_parser_wasm/src/serializer_dispatch.rs
//
// This file is included via `include!()` in serializer.rs at module level.
// It has access to all imports and types from serializer.rs.
",
        tag = "generated"
    );

    // Group mappings by dispatch type
    let statements: Vec<&SerializeMapping> = SERIALIZE_SCHEMA
        .iter()
        .filter(|m| m.dispatch == DispatchType::Statement)
        .collect();
    let expressions: Vec<&SerializeMapping> = SERIALIZE_SCHEMA
        .iter()
        .filter(|m| m.dispatch == DispatchType::Expression)
        .collect();
    let types: Vec<&SerializeMapping> = SERIALIZE_SCHEMA
        .iter()
        .filter(|m| m.dispatch == DispatchType::Type)
        .collect();

    let stmt_method = build_dispatch_method(
        "serialize_statement_dispatch",
        "stmt",
        quote!(&ast::statement::Statement<Loc, Loc>),
        quote!(ast::statement::StatementInner),
        format_ident!("StatementInner"),
        &statements,
    );
    let expr_method = build_dispatch_method(
        "serialize_expression_dispatch",
        "expr",
        quote!(&ast::expression::Expression<Loc, Loc>),
        quote!(ast::expression::ExpressionInner),
        format_ident!("ExpressionInner"),
        &expressions,
    );
    let type_method = build_dispatch_method(
        "serialize_type_dispatch",
        "ty",
        quote!(&ast::types::Type<Loc, Loc>),
        quote!(ast::types::TypeInner),
        format_ident!("TypeInner"),
        &types,
    );

    let body = quote! {
        impl<'a> Serializer<'a> {
            #stmt_method

            #expr_method

            #type_method
        }
    };

    let parsed = syn::parse_file(&body.to_string())
        .expect("generated dispatch tokens should parse as valid Rust");
    let formatted = prettyplease::unparse(&parsed);

    print!("{}{}", header, formatted);
}

fn build_dispatch_method(
    method_name: &str,
    param_name: &str,
    param_type: TokenStream,
    inner_type_path: TokenStream,
    inner_short: proc_macro2::Ident,
    mappings: &[&SerializeMapping],
) -> TokenStream {
    let method_ident = format_ident!("{}", method_name);
    let param_ident = format_ident!("{}", param_name);

    let arms = mappings
        .iter()
        .map(|mapping| build_match_arm(mapping, &inner_short));

    quote! {
        fn #method_ident(
            &mut self,
            #param_ident: #param_type,
        ) {
            use #inner_type_path;
            match &**#param_ident {
                #(#arms)*
            }
        }
    }
}

fn build_match_arm(mapping: &SerializeMapping, inner_short: &proc_macro2::Ident) -> TokenStream {
    let variant = format_ident!("{}", mapping.variant);
    let bindings = parse_tokens(mapping.bindings, "bindings");
    let node_kind = format_ident!("{}", mapping.node_kind_name);

    match &mapping.body {
        SerializeBody::Leaf => {
            quote! {
                #inner_short::#variant { #bindings } => {
                    self.write_node_header(NodeKind::#node_kind, loc);
                }
            }
        }
        SerializeBody::Mechanical(exprs) => {
            let stmts = exprs.iter().map(|expr_str| {
                let expr = parse_tokens(expr_str, "mechanical expr");
                quote! { #expr; }
            });
            quote! {
                #inner_short::#variant { #bindings } => {
                    self.write_node_header(NodeKind::#node_kind, loc);
                    #(#stmts)*
                }
            }
        }
        SerializeBody::Delegate(delegate_str) => {
            let delegate = parse_tokens(delegate_str, "delegate expr");
            quote! {
                #inner_short::#variant { #bindings } => {
                    #delegate;
                }
            }
        }
    }
}

/// Parse a stringified Rust source fragment into a TokenStream.
///
/// The strings come from `stringify!()` in `define_nodes!`, which preserves
/// every token but loses the original spacing. Re-tokenizing with
/// `proc_macro2` produces a TokenStream with proper spans, so `quote!` and
/// `prettyplease` can lay it out correctly.
fn parse_tokens(s: &str, what: &str) -> TokenStream {
    TokenStream::from_str(s)
        .unwrap_or_else(|err| panic!("failed to parse {what} fragment {s:?}: {err}"))
}

// ---------------------------------------------------------------------------
// ESTree visitor keys codegen (`--estree-visitor-keys`)
// ---------------------------------------------------------------------------

/// Property names to exclude per node when emitting visitor keys. Mirrors
/// the upstream `EXCLUDE_PROPERTIES_FROM_NODE` table in
/// `xplat/static_h/tools/hermes-parser/js/scripts/utils/scriptUtils.js`.
fn excluded_visitor_props(node: &str) -> &'static [&'static str] {
    match node {
        // upstream: this property is only needed for TS
        "PropertyDefinition" => &["tsModifiers"],
        _ => &[],
    }
}

/// Set of NodeKind names whose visitor keys are collapsed into the single
/// `Literal` entry by upstream's `LITERAL_TYPES` set. We omit them entirely
/// from the emitted map and emit `Literal: []` instead.
const LITERAL_COLLAPSED_KINDS: &[&str] = &[
    "BigIntLiteral",
    "BooleanLiteral",
    "NullLiteral",
    "NumericLiteral",
    "RegExpLiteral",
    "StringLiteral",
];

/// NodeKinds retained only to preserve the append-only wire IDs. The current
/// serializer never emits them, so they have no corresponding ESTree surface.
const UNEMITTED_WIRE_KINDS: &[&str] = &[
    "EnumBody",
    "RendersType",
    "RendersMaybeType",
    "RendersStarType",
];

/// Hard-coded visitor-key overrides applied after the schema-driven map is
/// built. The first four mirror the overrides in upstream
/// `genESTreeVisitorKeys.js`. The remainder reconcile the schema's
/// wire-serialization order with the ESTree traversal order that upstream
/// emits — every entry below was diff-checked against
/// `xplat/static_h/tools/hermes-parser/js/hermes-parser/src/generated/ESTreeVisitorKeys.js`.
const VISITOR_KEY_OVERRIDES: &[(&str, &[&str])] = &[
    // Direct upstream overrides.
    ("IfStatement", &["test", "consequent", "alternate"]),
    (
        "ConditionalExpression",
        &["test", "consequent", "alternate"],
    ),
    ("WhileStatement", &["test", "body"]),
    ("VariableDeclarator", &["id", "init"]),
    // Reconciliation overrides: schema wire-order differs from upstream
    // ESTree visitor order. Upstream's order reflects child traversal
    // semantics (e.g. body is visited last for class declarations).
    (
        "ArrowFunctionExpression",
        &[
            "params",
            "body",
            "typeParameters",
            "returnType",
            "predicate",
        ],
    ),
    (
        "TaggedTemplateExpression",
        &["tag", "typeArguments", "quasi"],
    ),
    (
        "ClassDeclaration",
        &[
            "id",
            "typeParameters",
            "superClass",
            "superTypeArguments",
            "implements",
            "decorators",
            "body",
        ],
    ),
    (
        "ClassExpression",
        &[
            "id",
            "typeParameters",
            "superClass",
            "superTypeArguments",
            "implements",
            "decorators",
            "body",
        ],
    ),
    (
        "ComponentDeclaration",
        &["id", "params", "body", "typeParameters", "rendersType"],
    ),
    (
        "ComponentTypeAnnotation",
        &["params", "rest", "typeParameters", "rendersType"],
    ),
    (
        "DeclareClass",
        &[
            "id",
            "typeParameters",
            "extends",
            "implements",
            "mixins",
            "body",
        ],
    ),
    (
        "DeclareInterface",
        &["id", "typeParameters", "extends", "body"],
    ),
    (
        "ExportAllDeclaration",
        &["exported", "source", "attributes"],
    ),
    ("ExportSpecifier", &["exported", "local"]),
    (
        "FunctionDeclaration",
        &[
            "id",
            "params",
            "body",
            "typeParameters",
            "returnType",
            "predicate",
        ],
    ),
    (
        "FunctionExpression",
        &[
            "id",
            "params",
            "body",
            "typeParameters",
            "returnType",
            "predicate",
        ],
    ),
    (
        "FunctionTypeAnnotation",
        &["params", "this", "returnType", "rest", "typeParameters"],
    ),
    (
        "HookDeclaration",
        &["id", "params", "body", "typeParameters", "returnType"],
    ),
    (
        "InterfaceDeclaration",
        &["id", "typeParameters", "extends", "body"],
    ),
    (
        "JSXElement",
        &["openingElement", "children", "closingElement"],
    ),
    (
        "PropertyDefinition",
        &["key", "value", "decorators", "variance", "typeAnnotation"],
    ),
];

/// Per-node property exclusions on top of `excluded_visitor_props`.
/// Used when the schema's Node-typed slot exists but is always emitted as
/// a null wire value (so it has no meaningful child to traverse), or when
/// upstream intentionally omits the field from visitor traversal.
///
/// Each entry is verified against upstream
/// `xplat/static_h/tools/hermes-parser/js/hermes-parser/src/generated/ESTreeVisitorKeys.js`.
fn extra_visitor_excludes(node: &str) -> &'static [&'static str] {
    match node {
        // Schema has `value: Node` but the serializer always writes null
        // (BigIntLiteralTypeAnnotation never carries a child node).
        "BigIntLiteralTypeAnnotation" => &["value"],
        // Hermes-only fields: not present in upstream visitor traversal.
        "PrivateIdentifier" => &["typeAnnotation"],
        "PropertyDefinition" => &["tsModifiers"],
        _ => &[],
    }
}

/// Per-node visitor-key INSERTIONS — fields present in upstream but not in
/// our schema that should still be emitted as visitor keys (slots that
/// upstream's adapter synthesizes). Verified against upstream.
fn extra_visitor_inserts(node: &str) -> &'static [&'static str] {
    match node {
        // Upstream DeclareComponent visitor keys are
        // `['id', 'params', 'rest', 'typeParameters', 'rendersType']`.
        // Schema now includes `rest` natively; this entry pins the upstream
        // order so the generated visitor keys list matches byte-for-byte.
        "DeclareComponent" => &["id", "params", "rest", "typeParameters", "rendersType"],
        _ => &[],
    }
}

fn generate_estree_visitor_keys() {
    // Header: copy verbatim from upstream's `formatAndWriteSrcArtifact` HEADER
    // template (with `flow=false`, which produces `@noflow`). The generated-file
    // tag is split with concatenation via the `tag` interpolation so this
    // Rust source itself is not tagged as generated.
    let header = format!(
        "\
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @noflow
 * @format
 * @{tag}
 */

/*
 * !!! GENERATED FILE !!!
 *
 * Any manual changes to this file will be overwritten. To regenerate run \
 `buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- \
 --estree-visitor-keys`.
 */

// lint directives to let us do some basic validation of generated files
/* eslint no-undef: 'error', no-unused-vars: ['error', {{vars: \"local\"}}], no-redeclare: 'error' */
/* global NonNullable, Partial, Readonly, ReadonlyArray, $FlowFixMe */

'use strict';

module.exports = {{
",
        tag = "generated"
    );
    print!("{header}");

    // Build the visitor-keys map keyed by ESTree type name (the
    // `def.estree_type`, which collapses NodeKinds that share an ESTree type
    // such as `DeclareComponentAmbient` -> "DeclareComponent"). Use an
    // ordered map so output order is deterministic.
    let mut keys: std::collections::BTreeMap<&'static str, Vec<&'static str>> =
        std::collections::BTreeMap::new();

    for def in SCHEMA.iter() {
        // Skip Literal subtypes that upstream collapses into `Literal: []`.
        if def.name.starts_with("Babel")
            || LITERAL_COLLAPSED_KINDS.contains(&def.name)
            || UNEMITTED_WIRE_KINDS.contains(&def.name)
        {
            continue;
        }
        // Literal itself is custom-encoded and has no Node/NodeList children
        // in its ESTree shape; emit an empty entry.
        if def.custom_emit {
            keys.insert(def.estree_type, Vec::new());
            continue;
        }

        let upstream_excluded = excluded_visitor_props(def.estree_type);
        let extra_excluded = extra_visitor_excludes(def.estree_type);
        let mut entry: Vec<&'static str> = Vec::new();
        // Only include node-valued properties. `MaybeNode` is a wire-level
        // presence encoding for a nullable ESTree child.
        let consider = |name: &'static str, ty: &PropType, entry: &mut Vec<&'static str>| {
            if matches!(
                ty,
                PropType::Node
                    | PropType::NodeList
                    | PropType::NonEmptyNodeList
                    | PropType::OptionalNode
                    | PropType::MaybeNode
            ) && !upstream_excluded.contains(&name)
                && !extra_excluded.contains(&name)
            {
                entry.push(name);
            }
        };
        for (name, ty) in def.extra_pre_props.iter() {
            consider(name, ty, &mut entry);
        }
        for (name, ty) in def.properties.iter() {
            consider(name, ty, &mut entry);
        }
        for (name, ty) in def.extra_post_props.iter() {
            consider(name, ty, &mut entry);
        }
        // If two NodeKinds share an ESTree type (e.g. ComponentDeclaration
        // ambient form aliasing to DeclareComponent), the first one wins —
        // matches upstream behavior where there's a single JSON entry per
        // ESTree node.
        keys.entry(def.estree_type).or_insert(entry);
    }

    // Per-node insertions for upstream-only fields not in the Rust schema
    // (synthesized by the JS adapter — see `extra_visitor_inserts`).
    for def in SCHEMA.iter() {
        if def.name.starts_with("Babel")
            || LITERAL_COLLAPSED_KINDS.contains(&def.name)
            || UNEMITTED_WIRE_KINDS.contains(&def.name)
        {
            continue;
        }
        let inserts = extra_visitor_inserts(def.estree_type);
        if !inserts.is_empty() {
            keys.insert(def.estree_type, inserts.to_vec());
        }
    }

    // Synthesize visitor-keys entries for ESTree node types our schema
    // doesn't model directly. ChainExpression wraps OptionalCall/OptionalMember
    // per upstream `HermesToESTreeAdapter.mapChainExpression`; the equivalent
    // shape is emitted by the WASM serializer.
    keys.insert("ChainExpression", vec!["expression"]);

    // Apply hard-coded order overrides.
    for (name, order) in VISITOR_KEY_OVERRIDES {
        if keys.contains_key(*name) {
            keys.insert(*name, order.to_vec());
        }
    }

    // Upstream emits these as legacy / collapsed entries AFTER the
    // alphabetized map (insertion order in JS preserves the original
    // alphabetic sort, then `Optional*` aliases and `Literal` are appended).
    // Our Rust schema defines OptionalMemberExpression / OptionalCallExpression
    // (kinds 56 & 58) and Literal (kind 75); pull them out of the alpha map
    // here and re-emit at the tail to match upstream byte-for-byte order.
    keys.remove("OptionalMemberExpression");
    keys.remove("OptionalCallExpression");
    keys.remove("Literal");

    // Emit alphabetically (BTreeMap iteration order). Match upstream's
    // 2-space indented JSON.stringify output exactly.
    for (name, props) in keys.iter() {
        print_visitor_keys_entry(name, props);
    }

    // Legacy aliases for prettier compat — appended after the alphabetized
    // map (matches upstream's append order). Look up via the freshly
    // computed map so any overrides above also flow through.
    let member = keys.get("MemberExpression").cloned().unwrap_or_default();
    print_visitor_keys_entry("OptionalMemberExpression", &member);
    let call = keys.get("CallExpression").cloned().unwrap_or_default();
    print_visitor_keys_entry("OptionalCallExpression", &call);

    // Final `Literal: []` — upstream emits this last after the literal
    // collapse loop deletes the individual literal subtype entries.
    print_visitor_keys_entry("Literal", &[]);

    println!("}};");
}

/// Generate the Flow companion `ESTreeVisitorKeys.js.flow`. This is a fixed
/// file (no schema content) that exports `VisitorKeys` as a `Readonly<{[string]:
/// ReadonlyArray<string>}>` and declares the `module.exports` shape. Mirrors
/// upstream `xplat/static_h/tools/hermes-parser/js/hermes-parser/src/generated/ESTreeVisitorKeys.js.flow`
/// byte-for-byte (with our regen header instead of the hand-written one).
///
/// Emitted via codegen so `regen.sh` (#9) covers both halves of the
/// `ESTreeVisitorKeys.js (+ .flow)` deliverable in a single regeneration
/// step. Without this, Flow consumers of `flow-parser/oxidized-src/generated/
/// ESTreeVisitorKeys` would receive untyped `any` for the visitor-keys export.
fn generate_estree_visitor_keys_flow() {
    let header = format!(
        "\
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 * @format
 * @{tag}
 */

/*
 * !!! GENERATED FILE !!!
 *
 * Any manual changes to this file will be overwritten. To regenerate run \
`buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- \
--estree-visitor-keys-flow`.
 */

'use strict';

export type VisitorKeys = Readonly<{{[key: string]: ReadonlyArray<string>}}>;

declare module.exports: VisitorKeys;
",
        tag = "generated"
    );
    print!("{header}");
}

/// Emit one entry of the visitor-keys object using a layout that is
/// equivalent to `JSON.stringify(obj, null, 2)` post-processed by prettier
/// with the project config (single quotes, trailing commas, 80-col wrap).
///
/// We emit multi-element arrays one item per line to match what the
/// upstream `genESTreeVisitorKeys.js` produces before prettier runs;
/// prettier will then collapse short arrays back to a single line and
/// keep long ones multi-line. The final-on-disk file should be fed
/// through prettier to normalize formatting.
fn print_visitor_keys_entry(name: &str, props: &[&str]) {
    if props.is_empty() {
        println!("  {name}: [],");
        return;
    }
    println!("  {name}: [");
    for p in props.iter() {
        println!("    '{p}',");
    }
    println!("  ],");
}

// ---------------------------------------------------------------------------
// ESTree Flow types validation (`--check-estree-types`)
// ---------------------------------------------------------------------------

/// Default fbsource-relative path to Flow's ESTree types, used when
/// `FLOW_ESTREE_TYPES_JS` is not set.
const DEFAULT_FLOW_ESTREE_TYPES_PATH: &str = "fbcode/flow/packages/flow-estree/src/types.js";

/// Names of NodeKinds that Flow's `types.js` does not surface as a single
/// `export interface` declaration. Each entry is verified by hand:
///
/// - **Refinement splits** — Flow models the node as multiple refined
///   interfaces (each with the same `+type:` literal) plus a union alias.
///   Our schema has the single concrete kind; the union is the consumer
///   type. e.g. `MemberExpression` exists upstream as
///   `MemberExpressionWith{Computed,NonComputed}Name` plus
///   `export type MemberExpression = …`.
/// - **Custom-encoded** — `Literal` (the only `custom_emit` kind) is
///   modeled as the `Literal` union over BigInt/Boolean/Null/
///   Numeric/RegExp/StringLiteral, not as a standalone interface.
const KNOWN_TYPES_WITHOUT_INTERFACE: &[&str] = &[
    // Refinement splits: types.js defines multiple interfaces sharing the
    // `+type` discriminant plus a union alias.
    "BinaryExpression",         // → BinaryExpressionWithoutIn | BinaryExpressionIn
    "MemberExpression",         // → MemberExpressionWith{,Non}ComputedName
    "MethodDefinition", // → MethodDefinition{Constructor,WithComputedName,WithNonComputedName}
    "PropertyDefinition", // → PropertyDefinitionWith{,Non}ComputedName
    "Property",         // → ObjectProperty{Non,}Shorthand{,Static} + Destructuring*
    "ObjectTypeProperty", // → ObjectType{MethodSignature,PropertySignature,AccessorSignature}
    "ExportNamedDeclaration", // → ExportNamedDeclarationWith{Specifiers,Declaration}
    "DeclareExportDeclaration", // → DeclareExportDeclaration{NamedWith{Declaration,Specifiers},Default}
    "TypeOperator",             // → Renders{,Star,Question}TypeOperator
    // Custom-encoded literal collapse.
    "Literal", // → Literal = BigIntLiteral | BooleanLiteral | …
    // Optional-chain refinements: types.js merges these into CallExpression /
    // MemberExpression with `+optional: boolean`.
    "OptionalCallExpression",
    "OptionalMemberExpression",
];

/// Pure cross-check: returns the list of NodeDef `estree_type` names from
/// `schema` that have no matching `export interface <name>` /
/// `export interface <name>\n` / `export type <name> =` declaration in
/// `types_source`, are emitted non-Babel nodes, AND are not in
/// `KNOWN_TYPES_WITHOUT_INTERFACE`. Caller decides whether to hard-fail.
/// Extracted so unit tests can verify the hard-fail path without invoking
/// `std::process::exit`.
fn estree_types_missing_kinds(schema: &[NodeDef], types_source: &str) -> Vec<&'static str> {
    let mut missing: Vec<&'static str> = Vec::new();
    for def in schema.iter() {
        if def.name.starts_with("Babel")
            || UNEMITTED_WIRE_KINDS.contains(&def.name)
            || KNOWN_TYPES_WITHOUT_INTERFACE.contains(&def.estree_type)
            || missing.contains(&def.estree_type)
        {
            continue;
        }
        let iface_needle = format!("export interface {} ", def.estree_type);
        let iface_extends = format!("export interface {}\n", def.estree_type);
        let union_needle = format!("export type {} =", def.estree_type);
        if !types_source.contains(&iface_needle)
            && !types_source.contains(&iface_extends)
            && !types_source.contains(&union_needle)
        {
            missing.push(def.estree_type);
        }
    }
    missing
}

/// Validate the Flow-owned `flow-estree/src/types.js` against the Rust schema.
///
/// The file contains hand-written per-node `interface` declarations and
/// hand-curated unions
/// (`ESNode`, `Statement`, `Expression`, `BindingName`, `AFunction`,
/// `Property`, `ChainElement`, `ModuleDeclaration`, `MemberExpression`,
/// `BinaryExpression`, …), discriminator-refined splits
/// (`MethodDefinitionConstructor` / `WithComputedName` /
/// `WithNonComputedName`, `ObjectPropertyWith{Non}Shorthand{Computed}Name`,
/// `ExportNamedDeclarationWith{Specifiers,Declaration}`, …), and pseudo-token
/// types (`Token`, `Comment`, `Position`, `SourceLocation`, `BaseNode`, …)
/// that the Rust schema does not encode.
///
/// The Rust schema owns serialized node kinds and property order, while
/// Flow's `types.js` owns the richer public consumer types. This check only
/// verifies that every serialized node kind has a corresponding public type;
/// it does not validate property shapes or unions.
fn check_estree_types() {
    let path = std::env::var("FLOW_ESTREE_TYPES_JS")
        .unwrap_or_else(|_| DEFAULT_FLOW_ESTREE_TYPES_PATH.to_string());
    let types_source = std::fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "failed to read Flow ESTree types at {path:?}: {err}\n\
             hint: run from the fbsource root, or set FLOW_ESTREE_TYPES_JS to \
             an absolute path"
        )
    });

    let missing = estree_types_missing_kinds(SCHEMA, &types_source);
    if !missing.is_empty() {
        eprintln!("error: SCHEMA NodeKinds missing from Flow ESTree types at {path}:");
        for name in &missing {
            eprintln!("  - {name}");
        }
        eprintln!(
            "Either add Flow-owned interfaces, or extend \
             KNOWN_TYPES_WITHOUT_INTERFACE in codegen.rs with attribution."
        );
        std::process::exit(1);
    }
}

// ---------------------------------------------------------------------------
// ESTree predicates codegen (`--estree-predicates`)
// ---------------------------------------------------------------------------

/// NodeKinds that get hand-written special-case predicates with an
/// `(X | MostTokens)` implies clause. Mirrors upstream's
/// `NODES_WITH_SPECIAL_HANDLING` in `genPredicateFunctions.js`.
const PREDICATE_SPECIAL_NODES: &[&str] = &["Identifier", "JSXIdentifier", "JSXText"];

/// ESTree type names that the Rust SCHEMA models but upstream's
/// `genPredicateFunctions.js` does NOT emit predicates for. Distinct from
/// `KNOWN_TYPES_WITHOUT_INTERFACE` (which is the cross-check exclusion set
/// for `--check-estree-types`): some kinds in that list (e.g. `MemberExpression`,
/// `MethodDefinition`, `Property`, `BinaryExpression`) DO get upstream
/// predicates because their union name is exported from `types.js`.
///
/// Each entry is verified against upstream
/// `xplat/static_h/tools/hermes-parser/js/hermes-estree/src/generated/predicates.js`:
///
/// - **Optional-chain refinements** — upstream merges `OptionalCallExpression`
///   / `OptionalMemberExpression` into `CallExpression` / `MemberExpression`
///   with `+optional: boolean`, so they're absent from upstream JSON.
const PREDICATE_EXCLUDED_TYPES: &[&str] = &[
    // Optional-chain refinements collapsed into Call/Member by upstream.
    "OptionalCallExpression",
    "OptionalMemberExpression",
    // Flow-only kinds that exist in our SCHEMA but not in upstream Hermes
    // ESTree JSON (so upstream emits no predicate for them).
    "InterpreterDirective",
];

/// ESTree node types that upstream emits a predicate for but our SCHEMA does
/// not directly model. Each entry is emitted as a bare-node predicate alongside
/// the schema-derived ones, so the resulting `predicates.js` matches upstream
/// byte-for-byte.
///
/// - `ChainExpression` is created by the `HermesToESTreeAdapter` chain-
///   expression fixup wrapping `OptionalCall` / `OptionalMember`. The
///   equivalent shape is emitted by the WASM serializer. Upstream JSON has the
///   entry; our schema does not.
const PREDICATE_EXTRA_NODES: &[&str] = &["ChainExpression"];

/// Token predicates emitted at the tail of `predicates.js`. Mirrors upstream's
/// hand-curated `TOKENS` array in
/// `xplat/static_h/tools/hermes-parser/js/scripts/genPredicateFunctions.js`.
/// Each entry is `(name, value, type)` where `type` is one of `"Punctuator"`,
/// `"Keyword"`, or `"Identifier"`. The order matches upstream verbatim so the
/// emitted predicates land in the same order downstream consumers expect.
const PREDICATE_TOKENS: &[(&str, &str, &str)] = &[
    // Both BinaryOperator and UnaryOperator
    ("Minus", "-", "Punctuator"),
    ("Plus", "+", "Punctuator"),
    // UnaryOperator
    ("LogicalNot", "!", "Punctuator"),
    ("UnaryNegation", "~", "Punctuator"),
    ("TypeOf", "typeof", "Keyword"),
    ("Void", "void", "Keyword"),
    ("Delete", "delete", "Keyword"),
    // BinaryOperator
    ("LooseEqual", "==", "Punctuator"),
    ("LooseNotEqual", "!=", "Punctuator"),
    ("StrictEqual", "===", "Punctuator"),
    ("StrictNotEqual", "!==", "Punctuator"),
    ("LessThan", "<", "Punctuator"),
    ("LessThanOrEqualTo", "<=", "Punctuator"),
    ("GreaterThan", ">", "Punctuator"),
    ("GreaterThanOrEqualTo", ">=", "Punctuator"),
    ("BitwiseLeftShift", "<<", "Punctuator"),
    ("BitwiseRightShift", ">>", "Punctuator"),
    ("BitwiseUnsignedRightShift", ">>>", "Punctuator"),
    ("Asterix", "*", "Punctuator"),
    ("ForwardSlash", "/", "Punctuator"),
    ("Percent", "%", "Punctuator"),
    ("Exponentiation", "**", "Punctuator"),
    ("BitwiseOR", "|", "Punctuator"),
    ("BitwiseXOR", "^", "Punctuator"),
    ("BitwiseAND", "&", "Punctuator"),
    ("In", "in", "Keyword"),
    ("InstanceOf", "instanceof", "Keyword"),
    // LogicalOperator
    ("LogicalOR", "||", "Punctuator"),
    ("LogicalAND", "&&", "Punctuator"),
    ("NullishCoalesce", "??", "Punctuator"),
    // AssignmentOperator
    ("Equal", "=", "Punctuator"),
    ("PlusEqual", "+=", "Punctuator"),
    ("MinusEqual", "-=", "Punctuator"),
    ("MultiplyEqual", "*=", "Punctuator"),
    ("DivideEqual", "/=", "Punctuator"),
    ("RemainderEqual", "%=", "Punctuator"),
    ("ExponentateEqual", "**=", "Punctuator"),
    ("BitwiseLeftShiftEqual", "<<=", "Punctuator"),
    ("BitwiseRightShiftEqual", ">>=", "Punctuator"),
    ("BitwiseUnsignedRightShiftEqual", ">>>=", "Punctuator"),
    ("BitwiseOREqual", "|=", "Punctuator"),
    ("BitwiseXOREqual", "^=", "Punctuator"),
    ("BitwiseANDEqual", "&=", "Punctuator"),
    ("LogicalOREqual", "||=", "Punctuator"),
    ("LogicalANDEqual", "&&=", "Punctuator"),
    ("NullishCoalesceEqual", "??=", "Punctuator"),
    // UpdateOperator
    ("Increment", "++", "Punctuator"),
    ("Decrement", "--", "Punctuator"),
    // Type Operators
    // These are duplicates of BinaryOperators, but here for convenience and clarity
    ("UnionType", "|", "Punctuator"),
    ("IntersectionType", "&", "Punctuator"),
    // Misc other keywords
    ("Break", "break", "Keyword"),
    ("Case", "case", "Keyword"),
    ("Catch", "catch", "Keyword"),
    ("Class", "class", "Keyword"),
    ("Const", "const", "Keyword"),
    ("Continue", "continue", "Keyword"),
    ("Debugger", "debugger", "Keyword"),
    ("Default", "default", "Keyword"),
    ("Do", "do", "Keyword"),
    ("Else", "else", "Keyword"),
    ("Enum", "enum", "Keyword"),
    ("Export", "export", "Keyword"),
    ("Extends", "extends", "Keyword"),
    ("Finally", "finally", "Keyword"),
    ("For", "for", "Keyword"),
    ("Function", "function", "Keyword"),
    ("If", "if", "Keyword"),
    ("Implements", "implements", "Keyword"),
    ("Import", "import", "Keyword"),
    ("Interface", "interface", "Keyword"),
    ("New", "new", "Keyword"),
    ("Return", "return", "Keyword"),
    ("Static", "static", "Keyword"),
    ("Super", "super", "Keyword"),
    ("Switch", "switch", "Keyword"),
    ("This", "this", "Keyword"),
    ("Throw", "throw", "Keyword"),
    ("Try", "try", "Keyword"),
    ("Var", "var", "Keyword"),
    ("While", "while", "Keyword"),
    ("With", "with", "Keyword"),
    ("Yield", "yield", "Keyword"),
    // these keywords aren't reported as Keyword tokens by the parser either
    // due to syntax ambiguity, or as they are flow-specific keywords
    ("As", "as", "Identifier"),
    ("Async", "async", "Identifier"),
    ("Await", "await", "Identifier"),
    ("Declare", "declare", "Identifier"),
    ("From", "from", "Identifier"),
    ("Get", "get", "Identifier"),
    ("Let", "let", "Identifier"),
    ("Module", "module", "Identifier"),
    ("Of", "of", "Identifier"),
    ("Set", "set", "Identifier"),
    ("Type", "type", "Identifier"),
    // Misc other punctuators
    ("Comma", ",", "Punctuator"),
    ("Colon", ":", "Punctuator"),
    ("Semicolon", ";", "Punctuator"),
    ("Dot", ".", "Punctuator"),
    ("DotDotDot", "...", "Punctuator"),
    ("OptionalChain", "?.", "Punctuator"),
    ("QuestionMark", "?", "Punctuator"),
    // could call these "round brackets" for consistency, but I think more people call them parentheses
    ("OpeningParenthesis", "(", "Punctuator"),
    ("ClosingParenthesis", ")", "Punctuator"),
    // could call these "Braces", but I think more people call them curlies
    ("OpeningCurlyBracket", "{", "Punctuator"),
    ("ClosingCurlyBracket", "}", "Punctuator"),
    // could call these "Chevrons", but I think more people call them angle brackets
    ("OpeningAngleBracket", "<", "Punctuator"),
    ("ClosingAngleBracket", ">", "Punctuator"),
];

/// Generate `flow-estree/src/generated/predicates.js`.
///
/// The output follows upstream `hermes-estree/src/generated/predicates.js`'s
/// layout while also covering Flow-specific serialized nodes: a
/// `/*:: import type { … } from '../types'; */` block followed by per-node
/// type-guard predicates, then literal/comment predicates, then 90+ token
/// predicates. The body is generated mechanically from `SCHEMA` plus the
/// hand-curated `PREDICATE_TOKENS` table copied from upstream's
/// `genPredicateFunctions.js`.
fn generate_estree_predicates() {
    // Build the bare-node estree-type list from SCHEMA + extras, then sort
    // case-insensitively (matches upstream JSON's ordering, which puts
    // `DeclaredPredicate` before `DeclareEnum`, `NullableTypeAnnotation`
    // before `NullLiteralTypeAnnotation`, etc.). Excludes literal subtypes
    // (collapsed to `Literal` upstream), special-case nodes
    // (Identifier/JSXIdentifier/JSXText), the custom-encoded `Literal`
    // (handled separately below), and the predicate exclusion list (TS-only
    // kinds, optional-chain refinements, Flow-only kinds, union aliases
    // without an upstream predicate).
    let mut bare_nodes: Vec<&'static str> = Vec::new();
    for def in SCHEMA.iter() {
        if def.name.starts_with("Babel") {
            continue;
        }
        if UNEMITTED_WIRE_KINDS.contains(&def.name) {
            continue;
        }
        if LITERAL_COLLAPSED_KINDS.contains(&def.name) {
            continue;
        }
        if PREDICATE_SPECIAL_NODES.contains(&def.estree_type) {
            continue;
        }
        if def.custom_emit {
            // Literal — emitted explicitly after the bare-node block.
            continue;
        }
        if PREDICATE_EXCLUDED_TYPES.contains(&def.estree_type) {
            continue;
        }
        if !bare_nodes.contains(&def.estree_type) {
            bare_nodes.push(def.estree_type);
        }
    }
    for extra in PREDICATE_EXTRA_NODES {
        if !bare_nodes.contains(extra) {
            bare_nodes.push(extra);
        }
    }
    // Case-insensitive ASCII sort. Matches upstream JSON's `DeclaredPredicate`
    // < `DeclareEnum` (since uppercase 'D' / 'E' compare equal to lowercase
    // 'd' / 'e' here, the seventh char tiebreaks: 'D' vs 'E').
    bare_nodes.sort_by(|a, b| {
        a.bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
    });

    // Header — matches upstream's `formatAndWriteSrcArtifact({flow:
    // 'strict-local'})` template byte-for-byte (Copyright + @flow strict-local
    // + generated-file marker + lint pragmas + 'use strict';). Tag is split via
    // interpolation so this Rust source is not itself flagged as generated.
    let header = format!(
        "\
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict-local
 * @{tag}
 */

/*
 * !!! GENERATED FILE !!!
 *
 * Any manual changes to this file will be overwritten. To regenerate run \
`buck run fbcode//flow/rust_port/crates/flow_parser_wasm:codegen -- \
--estree-predicates`.
 */

// lint directives to let us do some basic validation of generated files
/* eslint no-undef: 'error', no-unused-vars: ['error', {{vars: \"local\"}}], no-redeclare: 'error' */
/* global NonNullable, Partial, Readonly, ReadonlyArray, $FlowFixMe */

'use strict';

",
        tag = "generated"
    );
    print!("{header}");

    // Import block. Order matches upstream's `nodeTypesToImport` push order:
    //   1. hard-coded prefix (ESNode, Token, AFunction, ClassMember, six
    //      literal subtypes)
    //   2. special-case nodes (Identifier, JSXIdentifier, JSXText)
    //   3. alphabetized bare-node estree types
    //   4. `Literal`
    //   5. `LineComment`, `BlockComment`
    //   6. `MostTokens`
    println!("/*::");
    println!("import type {{");
    println!("  ESNode,");
    println!("  Token,");
    println!("  AFunction,");
    println!("  ClassMember,");
    println!("  BigIntLiteral,");
    println!("  BooleanLiteral,");
    println!("  NullLiteral,");
    println!("  NumericLiteral,");
    println!("  RegExpLiteral,");
    println!("  StringLiteral,");
    for special in PREDICATE_SPECIAL_NODES {
        println!("  {special},");
    }
    for name in bare_nodes.iter() {
        println!("  {name},");
    }
    println!("  Literal,");
    println!("  LineComment,");
    println!("  BlockComment,");
    println!("  MostTokens,");
    println!("}} from '../types';");
    println!("*/");
    println!();

    // Special-case predicates (Identifier / JSXIdentifier / JSXText) —
    // emitted with `(X | MostTokens)` implies clause. Whitespace mirrors
    // upstream's template-string output (note the trailing two-space line
    // after each function before the joining blank line).
    for special in PREDICATE_SPECIAL_NODES {
        println!();
        println!(
            "export function is{special}(node /*: ESNode | Token */) /*: implies node is ({special} | MostTokens) */ {{"
        );
        println!("  return node.type === '{special}';");
        println!("}}");
        print!("  ");
        println!();
    }

    // Bare-node predicates (alphabetical). Trailing four-space line per
    // upstream template-string output.
    for name in bare_nodes.iter() {
        println!();
        println!(
            "export function is{name}(node /*: ESNode | Token */) /*: implies node is {name} */ {{"
        );
        println!("  return node.type === '{name}';");
        println!("}}");
        print!("    ");
        println!();
    }

    // `Literal` predicate — appended after the bare-node block (mirrors
    // upstream's `.concat('Literal')` on the iteration list).
    println!();
    println!(
        "export function isLiteral(node /*: ESNode | Token */) /*: implies node is Literal */ {{"
    );
    println!("  return node.type === 'Literal';");
    println!("}}");
    print!("    ");
    println!();

    // Comment predicates (Line, Block) — wire `node.type === 'Line'` /
    // `'Block'` to `LineComment` / `BlockComment` interface refinement.
    for (token_type, comment_name) in [("Line", "LineComment"), ("Block", "BlockComment")] {
        println!();
        println!(
            "export function is{comment_name}(node /*: ESNode | Token */) /*: implies node is (MostTokens | {comment_name}) */ {{"
        );
        println!("  return node.type === '{token_type}';");
        println!("}}");
        print!("    ");
        println!();
    }

    // Token predicates — Identifier-typed entries get the
    // `(Identifier && name === X) || (Keyword && value === X)` form (those
    // are flow-specific or syntactically ambiguous keywords); everything
    // else gets the simple `node.type === T && node.value === X` form.
    for (name, token, token_type) in PREDICATE_TOKENS {
        println!();
        if *token_type == "Identifier" {
            println!(
                "export function is{name}Keyword(node /*: ESNode | Token */) /*: implies node is (Identifier | MostTokens) */ {{"
            );
            println!("  return (");
            println!("    (node.type === 'Identifier' && node.name === '{token}') ||");
            println!("    (node.type === 'Keyword' && node.value === '{token}')");
            println!("  );");
            println!("}}");
        } else {
            println!(
                "export function is{name}Token(node /*: ESNode | Token */) /*: implies node is MostTokens */ {{"
            );
            println!("  return node.type === '{token_type}' && node.value === '{token}';");
            println!("}}");
        }
        print!("      ");
        println!();
    }
}

// ---------------------------------------------------------------------------
// ESTree selector types codegen (`--estree-selectors`)
// ---------------------------------------------------------------------------

/// Default fbsource-relative path to upstream
/// `hermes-estree/src/generated/HermesESTreeSelectorTypes.js.flow`.
const DEFAULT_HERMES_ESTREE_SELECTOR_TYPES_PATH: &str = "xplat/static_h/tools/hermes-parser/js/hermes-estree/src/generated/HermesESTreeSelectorTypes.js.flow";

/// Generate `flow-estree/src/generated/HermesESTreeSelectorTypes.js.flow`.
///
/// Upstream intentionally checks in a tiny hand-written selector surface that
/// only types selectors used by local code; `selectors.js` has a typed fallback
/// indexer for all other ESQuery selector strings. Mirroring that file keeps
/// this fork's Flow surface checked without generating thousands of invalid
/// refinement interfaces for upstream's union-split ESTree types.
fn generate_estree_selectors() {
    let path = std::env::var("HERMES_ESTREE_SELECTOR_TYPES_JS")
        .unwrap_or_else(|_| DEFAULT_HERMES_ESTREE_SELECTOR_TYPES_PATH.to_string());
    let upstream = std::fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "failed to read upstream hermes-estree selector types at {path:?}: {err}\n\
             hint: run from the fbsource root, or set HERMES_ESTREE_SELECTOR_TYPES_JS to \
             an absolute path"
        )
    });
    print!("{upstream}");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the `--check-estree-types` cross-check fires when a SCHEMA
    /// NodeKind has no matching Flow-owned declaration.
    #[test]
    fn estree_types_cross_check_flags_missing_kind() {
        // Synthetic SCHEMA with one kind that the type source does not declare.
        let synthetic_schema: &[NodeDef] = &[NodeDef {
            kind_id: 9999,
            name: "FlowOnlyTotallyMadeUpKind",
            estree_type: "FlowOnlyTotallyMadeUpKind",
            properties: &[],
            extra_pre_props: &[],
            extra_post_props: &[],
            nested_object_props: &[],
            custom_emit: false,
        }];
        let types_source = "export interface SomeOtherKind extends BaseNode {}\n";

        let missing = estree_types_missing_kinds(synthetic_schema, types_source);
        assert_eq!(
            missing,
            vec!["FlowOnlyTotallyMadeUpKind"],
            "cross-check should flag a SCHEMA kind absent from the type source",
        );
    }

    /// Negative case: the type source contains the kind, so the check passes.
    #[test]
    fn estree_types_cross_check_passes_when_present() {
        let synthetic_schema: &[NodeDef] = &[NodeDef {
            kind_id: 9999,
            name: "PresentKind",
            estree_type: "PresentKind",
            properties: &[],
            extra_pre_props: &[],
            extra_post_props: &[],
            nested_object_props: &[],
            custom_emit: false,
        }];
        let types_source = "export interface PresentKind extends BaseNode {}\n";

        let missing = estree_types_missing_kinds(synthetic_schema, types_source);
        assert!(
            missing.is_empty(),
            "cross-check should pass when the type source declares the kind, got {missing:?}",
        );
    }

    /// `KNOWN_TYPES_WITHOUT_INTERFACE` entries are exempt from the cross-check.
    #[test]
    fn estree_types_cross_check_respects_known_exclusion_list() {
        // Pick the first entry from KNOWN_TYPES_WITHOUT_INTERFACE — guaranteed
        // to be a real exclusion-list name.
        let excluded = KNOWN_TYPES_WITHOUT_INTERFACE[0];
        let synthetic_schema: &[NodeDef] = &[NodeDef {
            kind_id: 9999,
            name: excluded,
            estree_type: excluded,
            properties: &[],
            extra_pre_props: &[],
            extra_post_props: &[],
            nested_object_props: &[],
            custom_emit: false,
        }];
        let types_source = ""; // empty — would otherwise flag

        let missing = estree_types_missing_kinds(synthetic_schema, types_source);
        assert!(
            missing.is_empty(),
            "kinds in KNOWN_TYPES_WITHOUT_INTERFACE should be exempt, got {missing:?}",
        );
    }

    /// Wire-only compatibility entries are not part of the ESTree surface.
    #[test]
    fn estree_types_cross_check_ignores_unemitted_wire_kinds() {
        let kind = UNEMITTED_WIRE_KINDS[0];
        let synthetic_schema: &[NodeDef] = &[NodeDef {
            kind_id: 9999,
            name: kind,
            estree_type: kind,
            properties: &[],
            extra_pre_props: &[],
            extra_post_props: &[],
            nested_object_props: &[],
            custom_emit: false,
        }];

        let missing = estree_types_missing_kinds(synthetic_schema, "");
        assert!(
            missing.is_empty(),
            "unemitted wire kinds should not require public ESTree types, got {missing:?}",
        );
    }

    /// Today's invariant: every emitted SCHEMA NodeKind is declared in Flow's
    /// types.js or is in the public-type exclusion list.
    #[test]
    fn estree_types_cross_check_passes_for_real_schema_today() {
        let path = std::env::var("FLOW_ESTREE_TYPES_JS")
            .unwrap_or_else(|_| DEFAULT_FLOW_ESTREE_TYPES_PATH.to_string());
        let Ok(types_source) = std::fs::read_to_string(&path) else {
            // The validation command checks this unconditionally; the unit
            // test skips when the source is outside its sandbox.
            return;
        };
        let missing = estree_types_missing_kinds(SCHEMA, &types_source);
        assert!(
            missing.is_empty(),
            "SCHEMA NodeKinds missing from Flow ESTree types at {path}: {missing:?}\n\
             Either add a Flow-owned interface or extend \
             KNOWN_TYPES_WITHOUT_INTERFACE in codegen.rs with attribution.",
        );
    }
}
