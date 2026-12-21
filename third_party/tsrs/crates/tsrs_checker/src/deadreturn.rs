//! Return-type inference that cannot add a candidate (`TSRS_DEAD_RETURN_INFERENCE`; on in fast mode, off under
//! Go-compatible history; docs/DEBUGGING.md).
//!
//! Before inferring a generic call's type arguments from its arguments, `inferTypeArguments` infers from the call's
//! contextual type to the signature's return type, twice: into the call's inference context, and into a separate
//! context for the return mapper. It walks whenever `couldContainTypeVariables` says the return type may contain a type
//! variable, which it says for any object literal type and for type references with such type arguments. A walk adds
//! candidates only for the context's type parameters, which are the signature's own, so when the declared return type
//! names none of them neither walk can add one. It still compares the contextual type with the return type member by
//! member, and between two declarations of one large generic class (two copies of a library in one program) that takes
//! millions of steps: elysia's `app.use(OpenAPI(a))` took 10.2M `inferFromTypes` steps, created 5.5M types and spent
//! 6.6 of the config's 7.3 s there, and tsgo's instantiation limits (TS2589, TS5114) fire inside the walk.
//!
//! In fast mode such a walk gets a budget of `BUDGET` `inferFromTypes` steps of its own. Steps of other walks that run
//! while it does (a member type it resolves for the first time can check a whole initializer) do not count, and the
//! walk does not go through the inference memo, so whether it runs out depends only on the two types, not on what was
//! checked or cached before it (check order, checker count). When it runs out, the walk stops, the second walk is
//! skipped (it could add nothing either), and the call reports TS2589, the error TypeScript gives when it stops
//! instantiating, so the user sees that checking gave up there. A walk under the budget runs to the end, as in tsgo.
//! Stopping changes no inference: the walk could add no candidate, and the return mapper it feeds is left unset, as
//! after a finished walk that adds none. What it changes is output where tsgo walks past the budget: the call gets this
//! TS2589 whether or not tsgo's own limits fire inside the walk, and errors those limits would have reported later in
//! the walk (TS2589, TS5114) are not reported. The type and instantiation counters drop. `TSRS_DEAD_RETURN_INFERENCE=0`
//! turns it off; `=1` forces it on under Go-compatible history too; `TSRS_DEAD_RETURN_BUDGET=<steps>` sets the budget.
//!
//! "Names none of them" is read from the declared return type annotation, so it is decided only where the
//! annotation is the whole story: a declared, uninstantiated, non-composite signature without a body (a declaration
//! file, a function or constructor type, a call, construct or method signature) whose type parameters are all declared
//! on that declaration. The signature's type parameters are in scope only inside the declaration, so an annotation that
//! contains no identifier spelled like one of them (and no `typeof` query, `this` type or `JSDocTypeExpression`)
//! cannot refer to them. The answer is cached in the signature's flags.

use crate::*;
use std::sync::OnceLock;
use tsrs_ast as ast;

/// The default budget in `inferFromTypes` steps, about 60 ms of walking. In the 1,392 top-400 configs every such walk
/// but elysia's took fewer than 1,000 steps; elysia's takes 10.2M.
const BUDGET: u32 = 100_000;

fn env_mode() -> Option<bool> {
    static MODE: OnceLock<Option<bool>> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("TSRS_DEAD_RETURN_INFERENCE").as_deref() {
        Ok("0" | "off") => Some(false),
        Ok("1" | "on") => Some(true),
        _ => None,
    })
}

/// The step budget for a checker created now, or `None` when the walks run as in tsgo.
pub fn dead_return_budget() -> Option<u32> {
    static BUDGET_ENV: OnceLock<u32> = OnceLock::new();
    let on = env_mode().unwrap_or_else(|| !tsrs_core::compat::go_compatible_history());
    on.then(|| {
        *BUDGET_ENV.get_or_init(|| {
            std::env::var("TSRS_DEAD_RETURN_BUDGET")
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|&n| n > 0)
                .unwrap_or(BUDGET)
        })
    })
}

/// Whether the type node `node` may refer to a type parameter named in `names`.
fn names_any(node: P<Node>, names: &[&'static str]) -> bool {
    match node.kind() {
        Kind::Identifier => return names.contains(&node.text()),
        Kind::TypeQuery | Kind::ThisType | Kind::JSDocTypeExpression => return true,
        _ => {}
    }
    node.for_each_child(&mut |child| names_any(child, names))
}

impl Checker {
    /// True if inferring from a contextual type to `signature`'s return type cannot add a candidate, because its
    /// declared return type names none of its type parameters (see the module docs). Cached per signature.
    pub(crate) fn return_type_names_no_type_parameter(signature: P<Signature>) -> bool {
        if signature.target().is_some() || signature.type_parameters().is_empty() {
            return false;
        }
        let flags = signature.flags.get();
        if flags.intersects(SignatureFlags::ReturnTypeNamesChecked) {
            return flags.intersects(SignatureFlags::ReturnTypeNamesNoTypeParameter);
        }
        let result = Self::declared_return_type_names_no_type_parameter(signature);
        // A signature frozen by the shared type graph is read by other threads; it is just checked again.
        if !tsrs_core::sharedgraph::frozen(&*signature) {
            let mut flags = flags | SignatureFlags::ReturnTypeNamesChecked;
            if result {
                flags |= SignatureFlags::ReturnTypeNamesNoTypeParameter;
            }
            signature.flags.set(flags);
        }
        result
    }

    fn declared_return_type_names_no_type_parameter(signature: P<Signature>) -> bool {
        if signature.composite().is_some() {
            return false;
        }
        let Some(declaration) = signature.declaration() else {
            return false;
        };
        let Some(file) = ast::get_source_file_of_node(declaration) else {
            return false;
        };
        let bodiless = file.is_declaration_file()
            || matches!(
                declaration.kind(),
                Kind::FunctionType
                    | Kind::ConstructorType
                    | Kind::CallSignature
                    | Kind::ConstructSignature
                    | Kind::MethodSignature
            );
        if !bodiless {
            return false;
        }
        let Some(return_type) = declaration.type_node() else {
            return false;
        };
        let mut names: Vec<&'static str> = Vec::with_capacity(signature.type_parameters().len());
        for &type_parameter in signature.type_parameters() {
            let Some(symbol) = type_parameter.symbol() else {
                return false;
            };
            let declared_here = symbol
                .declarations()
                .iter()
                .all(|d| d.kind() == Kind::TypeParameter && d.parent() == Some(declaration));
            if symbol.declarations().is_empty() || !declared_here {
                return false;
            }
            names.push(symbol.name());
        }
        !names_any(return_type, &names)
    }
}
