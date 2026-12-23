/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Flow Definitions
//!
//! Flow syntax that the JavaScript and TypeScript AST cannot express. The rest
//! of a Flow program is represented with the shared nodes: Flow-only types are
//! variants of [`TSType`], object type members are variants of [`TSSignature`],
//! and Flow-only declarations and expressions are variants of [`Declaration`],
//! [`Statement`] and [`Expression`].
//!
//! ## References
//! - [Flow documentation](https://flow.org/en/docs/)
#![expect(missing_docs)] // TODO: document individual struct fields

// NB: `#[span]`, `#[scope(...)]`,`#[visit(...)]` and `#[generate_derive(...)]` do NOT do anything to the code.
// They are purely markers for codegen used in `tasks/ast_tools`. See docs in that crate.
// Read [`macro@flow_oxc_ast_macros::ast`] for more information.

use std::cell::Cell;

use flow_oxc_allocator::Box;
use flow_oxc_allocator::CloneIn;
use flow_oxc_allocator::Dummy;
use flow_oxc_allocator::GetAddress;
use flow_oxc_allocator::ReplaceWith;
use flow_oxc_allocator::TakeIn;
use flow_oxc_allocator::UnstableAddress;
use flow_oxc_allocator::Vec;
use flow_oxc_ast_macros::ast;
use flow_oxc_estree::ESTree;
use flow_oxc_span::ContentEq;
use flow_oxc_span::GetSpan;
use flow_oxc_span::GetSpanMut;
use flow_oxc_span::Span;
use flow_oxc_syntax::node::GetNodeId;
use flow_oxc_syntax::node::NodeId;
use flow_oxc_syntax::scope::ScopeId;

use super::js::*;
use super::literal::*;
use super::ts::*;

/// Flow `mixed` type
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMixedKeyword {
    pub node_id: Cell<NodeId>,
    pub span: Span,
}

/// Flow `empty` type
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowEmptyKeyword {
    pub node_id: Cell<NodeId>,
    pub span: Span,
}

/// Flow existential type `*`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowExistsType {
    pub node_id: Cell<NodeId>,
    pub span: Span,
}

/// Implicit type argument `_` in `f<_>(x)`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowImplicitTypeArgument {
    pub node_id: Cell<NodeId>,
    pub span: Span,
}

/// Flow maybe type `?T`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowNullableType<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub type_annotation: TSType<'a>,
}

/// Flow function type
///
/// ## Example
/// ```js
/// type F = <T>(this: C, T, name?: string, ...rest: Array<T>) => void;
/// type H = hook (x: number) => void;
/// ```
#[ast(visit)]
#[scope]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowFunctionType<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub type_parameters: Option<Box<'a, TSTypeParameterDeclaration<'a>>>,
    pub this_param: Option<Box<'a, TSThisParameter<'a>>>,
    pub params: Vec<'a, FlowFunctionTypeParameter<'a>>,
    pub rest: Option<Box<'a, FlowFunctionTypeParameter<'a>>>,
    pub return_type: TSType<'a>,
    /// `hook (x: number) => void`
    pub hook: bool,
    pub scope_id: Cell<Option<ScopeId>>,
}

/// A parameter of a [`FlowFunctionType`]. Parameter names are labels, not bindings.
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowFunctionTypeParameter<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    /// `None` for an unnamed parameter, e.g. `(string) => void`.
    pub name: Option<IdentifierName<'a>>,
    pub type_annotation: TSType<'a>,
    pub optional: bool,
}

/// Flow component type
///
/// ## Example
/// ```js
/// type C = component(foo: string, 'data-bar' as bar?: number, ...rest: Props) renders Item;
/// ```
#[ast(visit)]
#[scope]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowComponentType<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub type_parameters: Option<Box<'a, TSTypeParameterDeclaration<'a>>>,
    pub params: Vec<'a, FlowComponentTypeParameter<'a>>,
    pub rest: Option<Box<'a, FlowComponentTypeRestParameter<'a>>>,
    pub renders: Option<Box<'a, FlowRendersType<'a>>>,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowComponentTypeParameter<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub name: FlowComponentParameterName<'a>,
    pub type_annotation: TSType<'a>,
    pub optional: bool,
}

#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowComponentTypeRestParameter<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub argument: Option<IdentifierName<'a>>,
    pub type_annotation: TSType<'a>,
    pub optional: bool,
}

/// The external name of a component parameter.
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(
    CloneIn,
    Dummy,
    ReplaceWith,
    TakeIn,
    ContentEq,
    ESTree,
    GetNodeId,
    GetSpan,
    GetSpanMut
)]
#[ts]
pub enum FlowComponentParameterName<'a> {
    Identifier(Box<'a, IdentifierName<'a>>) = 0,
    StringLiteral(Box<'a, StringLiteral<'a>>) = 1,
}

/// Flow render type
///
/// ## Example
/// ```js
/// type R = renders Item;
/// type M = renders? Item;
/// type S = renders* Item;
/// ```
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowRendersType<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub operator: FlowRendersOperator,
    pub type_annotation: TSType<'a>,
}

#[ast]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[generate_derive(CloneIn, Dummy, ContentEq, ESTree)]
#[ts]
pub enum FlowRendersOperator {
    /// `renders`
    Normal = 0,
    /// `renders?`
    Maybe = 1,
    /// `renders*`
    Star = 2,
}

/// Flow object type
///
/// ## Example
/// ```js
/// type O = {| +foo: string, [key: string]: number |};
/// type I = { ...O, bar(): void, ... };
/// ```
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowObjectType<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    /// `{| |}`
    pub exact: bool,
    /// `{ ... }`
    pub inexact: bool,
    pub members: Vec<'a, TSSignature<'a>>,
}

/// Flow inline interface type `interface extends A { foo: string }`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowInterfaceType<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub extends: Vec<'a, TSInterfaceHeritage<'a>>,
    pub body: Box<'a, TSInterfaceBody<'a>>,
}

/// Flow optional indexed access type `T?.[K]`
///
/// `optional` is `false` for the later accesses of a chain, e.g. the outer
/// access in `T?.[K][L]`.
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowOptionalIndexedAccessType<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub object_type: TSType<'a>,
    pub index_type: TSType<'a>,
    pub optional: bool,
}

/// A property, method, getter or setter of a Flow object type, interface or
/// declared class.
///
/// ## Example
/// ```js
/// type O = { +foo?: string, bar(x: number): void, get baz(): string, static proto qux: T };
/// ```
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowObjectTypeProperty<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub key: PropertyKey<'a>,
    pub computed: bool,
    /// The property type. A [`FlowFunctionType`] for methods, getters and setters.
    pub value: Option<TSType<'a>>,
    pub kind: FlowObjectTypePropertyKind,
    pub optional: bool,
    pub method: bool,
    pub r#static: bool,
    pub proto: bool,
    /// `+foo` or `readonly foo`
    pub readonly: bool,
    /// `-foo` or `writeonly foo`
    pub writeonly: bool,
    pub r#abstract: bool,
    pub r#override: bool,
    pub accessibility: Option<TSAccessibility>,
}

#[ast]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[generate_derive(CloneIn, Dummy, ContentEq, ESTree)]
#[ts]
pub enum FlowObjectTypePropertyKind {
    Init = 0,
    Get = 1,
    Set = 2,
}

/// Flow object type spread `{ ...T }`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowObjectTypeSpreadProperty<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub argument: TSType<'a>,
}

/// Flow indexer `[K]: V` or `[name: K]: V`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowObjectTypeIndexer<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub id: Option<IdentifierName<'a>>,
    pub key: TSType<'a>,
    pub value: TSType<'a>,
    pub optional: bool,
    pub r#static: bool,
    pub readonly: bool,
    pub writeonly: bool,
}

/// Flow call property `{ (x: number): string }`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowObjectTypeCallProperty<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub value: Box<'a, FlowFunctionType<'a>>,
    pub r#static: bool,
}

/// Flow internal slot `{ [[foo]]: T }`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowObjectTypeInternalSlot<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub id: IdentifierName<'a>,
    pub value: TSType<'a>,
    pub optional: bool,
    pub r#static: bool,
    pub method: bool,
}

/// Flow opaque type
///
/// ## Example
/// ```js
/// opaque type ID: string = string;
/// declare opaque type Token super Lower extends Upper;
/// ```
#[ast(visit)]
#[scope]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowOpaqueTypeDeclaration<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub id: BindingIdentifier<'a>,
    #[scope(enter_before)]
    pub type_parameters: Option<Box<'a, TSTypeParameterDeclaration<'a>>>,
    /// `T` in `opaque type A: T = B`
    pub legacy_upper_bound: Option<TSType<'a>>,
    /// `T` in `opaque type A super T = B`
    pub lower_bound: Option<TSType<'a>>,
    /// `T` in `opaque type A extends T = B`
    pub upper_bound: Option<TSType<'a>>,
    /// `B` in `opaque type A = B`; `None` when declared.
    pub impl_type: Option<TSType<'a>>,
    pub declare: bool,
    pub scope_id: Cell<Option<ScopeId>>,
}

/// Flow declared class
///
/// ## Example
/// ```js
/// declare class A<T> extends B<T> mixins C implements I { static foo(): void; +bar: T }
/// ```
#[ast(visit)]
#[scope]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowDeclareClass<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub id: BindingIdentifier<'a>,
    #[scope(enter_before)]
    pub type_parameters: Option<Box<'a, TSTypeParameterDeclaration<'a>>>,
    /// `extends B<T>`, or `extends B(C)` with a call
    pub extends: Option<FlowDeclareClassExtends<'a>>,
    pub mixins: Vec<'a, TSInterfaceHeritage<'a>>,
    pub implements: Vec<'a, TSClassImplements<'a>>,
    pub body: Box<'a, TSInterfaceBody<'a>>,
    pub r#abstract: bool,
    pub scope_id: Cell<Option<ScopeId>>,
}

/// The class after `extends` in a Flow declared class: `B<T>`, or a call such as `mixin(B)`.
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetAddress, GetNodeId, GetSpan, GetSpanMut)]
#[ts]
pub enum FlowDeclareClassExtends<'a> {
    TSInterfaceHeritage(Box<'a, TSInterfaceHeritage<'a>>) = 0,
    FlowDeclareClassExtendsCall(Box<'a, FlowDeclareClassExtendsCall<'a>>) = 1,
}

/// `mixin<T>(B)` in `declare class A extends mixin<T>(B) {}`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowDeclareClassExtendsCall<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub callee: TSTypeName<'a>,
    pub type_arguments: Option<Box<'a, TSTypeParameterInstantiation<'a>>>,
    pub argument: FlowDeclareClassExtends<'a>,
}

/// Flow declared function or hook
///
/// ## Example
/// ```js
/// declare function f<T>(T): string;
/// declare hook useFoo(): void;
/// ```
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowDeclareFunction<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub id: BindingIdentifier<'a>,
    pub type_annotation: Box<'a, FlowFunctionType<'a>>,
}

/// Flow `declare module.exports: T;`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowDeclareModuleExports<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub type_annotation: Box<'a, TSTypeAnnotation<'a>>,
}

/// Flow component declaration
///
/// ## Example
/// ```js
/// component Foo(bar: string, 'data-baz' as baz?: number = 1, ...rest: Props) renders Item {}
/// declare component Foo(bar: string) renders Item;
/// ```
#[ast(visit)]
#[scope(flags = ScopeFlags::Function)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowComponentDeclaration<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub id: BindingIdentifier<'a>,
    #[scope(enter_before)]
    pub type_parameters: Option<Box<'a, TSTypeParameterDeclaration<'a>>>,
    pub params: Box<'a, FlowComponentParameters<'a>>,
    pub renders: Option<Box<'a, FlowRendersType<'a>>>,
    /// `None` for a declared component.
    pub body: Option<Box<'a, FunctionBody<'a>>>,
    pub r#async: bool,
    pub declare: bool,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowComponentParameters<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub items: Vec<'a, FlowComponentParameter<'a>>,
    pub rest: Option<Box<'a, FlowComponentRestParameter<'a>>>,
}

/// `'data-baz' as baz?: number = 1`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
#[plural(FlowComponentParameterList)]
pub struct FlowComponentParameter<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub name: FlowComponentParameterName<'a>,
    pub local: BindingPattern<'a>,
    pub type_annotation: Option<Box<'a, TSTypeAnnotation<'a>>>,
    pub optional: bool,
    pub initializer: Option<Expression<'a>>,
    pub shorthand: bool,
}

/// `...rest: Props`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowComponentRestParameter<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub argument: BindingPattern<'a>,
    pub type_annotation: Option<Box<'a, TSTypeAnnotation<'a>>>,
    pub optional: bool,
}

/// Flow type cast `(x: T)`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowTypeCastExpression<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub expression: Expression<'a>,
    pub type_annotation: Box<'a, TSTypeAnnotation<'a>>,
}

/// Flow record expression `R {foo: 1}`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowRecordExpression<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub constructor: Expression<'a>,
    pub type_arguments: Option<Box<'a, TSTypeParameterInstantiation<'a>>>,
    pub properties: Box<'a, ObjectExpression<'a>>,
}

/// Flow match expression
///
/// ## Example
/// ```js
/// const s = match (x) {
///   1 | 2 => 'small',
///   {kind: 'big', const size} if size > 10 => 'huge',
///   _ => 'other',
/// };
/// ```
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchExpression<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub argument: Expression<'a>,
    pub cases: Vec<'a, FlowMatchExpressionCase<'a>>,
}

#[ast(visit)]
#[scope]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchExpressionCase<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub pattern: FlowMatchPattern<'a>,
    pub guard: Option<Expression<'a>>,
    pub body: Expression<'a>,
    pub scope_id: Cell<Option<ScopeId>>,
}

/// Flow match statement
///
/// ## Example
/// ```js
/// match (x) {
///   1 => { f(); }
///   _ => {}
/// }
/// ```
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchStatement<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub argument: Expression<'a>,
    pub cases: Vec<'a, FlowMatchStatementCase<'a>>,
}

#[ast(visit)]
#[scope]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchStatementCase<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub pattern: FlowMatchPattern<'a>,
    pub guard: Option<Expression<'a>>,
    pub body: Statement<'a>,
    pub scope_id: Cell<Option<ScopeId>>,
}

/// A pattern of a Flow match case.
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetAddress, GetNodeId, GetSpan, GetSpanMut)]
#[ts]
pub enum FlowMatchPattern<'a> {
    /// `_`
    Wildcard(Box<'a, FlowMatchWildcardPattern>) = 0,
    /// `1`
    NumericLiteral(Box<'a, NumericLiteral<'a>>) = 1,
    /// `1n`
    BigIntLiteral(Box<'a, BigIntLiteral<'a>>) = 2,
    /// `'a'`
    StringLiteral(Box<'a, StringLiteral<'a>>) = 3,
    /// `true`
    BooleanLiteral(Box<'a, BooleanLiteral>) = 4,
    /// `null`
    NullLiteral(Box<'a, NullLiteral>) = 5,
    /// `-1`
    UnaryExpression(Box<'a, UnaryExpression<'a>>) = 6,
    /// `foo`
    Identifier(Box<'a, IdentifierReference<'a>>) = 7,
    /// `Foo.bar`
    StaticMemberExpression(Box<'a, StaticMemberExpression<'a>>) = 8,
    /// `Foo['bar']`
    ComputedMemberExpression(Box<'a, ComputedMemberExpression<'a>>) = 9,
    /// `const x`
    Binding(Box<'a, FlowMatchBindingPattern<'a>>) = 10,
    /// `{foo: 1, ...rest}`
    Object(Box<'a, FlowMatchObjectPattern<'a>>) = 11,
    /// `[1, ...rest]`
    Array(Box<'a, FlowMatchArrayPattern<'a>>) = 12,
    /// `Foo {bar: 1}`
    Instance(Box<'a, FlowMatchInstancePattern<'a>>) = 13,
    /// `1 | 2`
    Or(Box<'a, FlowMatchOrPattern<'a>>) = 14,
    /// `[_, _] as x`
    As(Box<'a, FlowMatchAsPattern<'a>>) = 15,
}

#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchWildcardPattern {
    pub node_id: Cell<NodeId>,
    pub span: Span,
}

/// `const x` or `let x`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchBindingPattern<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub kind: VariableDeclarationKind,
    pub id: BindingIdentifier<'a>,
}

#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchObjectPattern<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub properties: Vec<'a, FlowMatchObjectPatternProperty<'a>>,
    pub rest: Option<Box<'a, FlowMatchRestPattern<'a>>>,
}

/// `foo: 1`, or `const foo` with `shorthand`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchObjectPatternProperty<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub key: PropertyKey<'a>,
    pub pattern: FlowMatchPattern<'a>,
    pub shorthand: bool,
}

#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchArrayPattern<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub elements: Vec<'a, FlowMatchPattern<'a>>,
    pub rest: Option<Box<'a, FlowMatchRestPattern<'a>>>,
}

/// `...`, `...const rest`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchRestPattern<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub argument: Option<Box<'a, FlowMatchBindingPattern<'a>>>,
}

#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchInstancePattern<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    /// An [`IdentifierReference`] or a [`StaticMemberExpression`] of them.
    pub constructor: Expression<'a>,
    pub properties: Box<'a, FlowMatchObjectPattern<'a>>,
}

#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchOrPattern<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub patterns: Vec<'a, FlowMatchPattern<'a>>,
}

/// `P as x` or `P as const x`
#[ast(visit)]
#[derive(Debug)]
#[generate_derive(CloneIn, Dummy, ReplaceWith, TakeIn)]
#[generate_derive(ContentEq, ESTree, GetNodeId, GetSpan, GetSpanMut, UnstableAddress)]
#[ts]
pub struct FlowMatchAsPattern<'a> {
    pub node_id: Cell<NodeId>,
    pub span: Span,
    pub pattern: FlowMatchPattern<'a>,
    /// `None` for `P as x`.
    pub kind: Option<VariableDeclarationKind>,
    pub id: BindingIdentifier<'a>,
}

/// The `of` type of a Flow enum, e.g. `string` in `enum E of string {}`.
#[ast]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[generate_derive(CloneIn, Dummy, ContentEq, ESTree)]
#[ts]
pub enum FlowEnumExplicitType {
    Boolean = 0,
    Number = 1,
    String = 2,
    Symbol = 3,
    BigInt = 4,
}
