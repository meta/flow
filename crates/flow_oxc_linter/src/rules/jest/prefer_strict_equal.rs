// @lint-ignore-every LICENSELINT
use flow_oxc_ast::AstKind;
use flow_oxc_macros::declare_oxc_lint;
use flow_oxc_semantic::AstNode;

use crate::context::ContextHost;
use crate::context::LintContext;
use crate::rule::Rule;
use crate::rules::shared::prefer_strict_equal::DOCUMENTATION;
use crate::rules::shared::prefer_strict_equal::run;

#[derive(Debug, Default, Clone)]
pub struct PreferStrictEqual;

declare_oxc_lint!(
    PreferStrictEqual,
    jest,
    style,
    suggestion,
    docs = DOCUMENTATION,
    version = "0.2.13",
);

impl Rule for PreferStrictEqual {
    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        let AstKind::CallExpression(_) = node.kind() else {
            return;
        };
        let _ = run(node, ctx);
    }

    fn should_run(&self, ctx: &ContextHost) -> bool {
        ctx.frameworks().is_test()
    }
}

#[test]
fn test() {
    use crate::fixer::FixKind;
    use crate::tester::Tester;

    // Note: Both Jest and Vitest share the same unit tests

    let pass = vec![
        ("expect(something).toStrictEqual(somethingElse);", None),
        ("a().toEqual('b')", None),
        ("expect(a);", None),
    ];

    let fail = vec![
        ("expect(something).toEqual(somethingElse);", None),
        ("expect(something).toEqual(somethingElse,);", None),
        ("expect(something)[\"toEqual\"](somethingElse);", None),
    ];

    let fix = vec![
        (
            "expect(something).toEqual(somethingElse);",
            "expect(something).toStrictEqual(somethingElse);",
            None,
        ),
        (
            "expect(something).toEqual(somethingElse,);",
            "expect(something).toStrictEqual(somethingElse,);",
            None,
        ),
        (
            "expect(something)[\"toEqual\"](somethingElse);",
            "expect(something)[\"toStrictEqual\"](somethingElse);",
            None,
        ),
    ];

    let mut fix = fix
        .into_iter()
        .map(|(source, expected, config)| (source, expected, config, FixKind::Suggestion))
        .collect::<Vec<_>>();
    fix.extend([
        (
            "expect({ a: undefined }).toEqual({});",
            "expect({ a: undefined }).toEqual({});",
            None,
            FixKind::Fix,
        ),
        (
            "expect({ a: undefined }).toEqual({});",
            "expect({ a: undefined }).toStrictEqual({});",
            None,
            FixKind::Suggestion,
        ),
    ]);

    Tester::new(
        PreferStrictEqual::NAME,
        PreferStrictEqual::PLUGIN,
        pass,
        fail,
    )
    .with_jest_plugin(true)
    .expect_fix(fix)
    .test_and_snapshot();
}
