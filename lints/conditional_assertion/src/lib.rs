use stiles_rust::{RuleId, RustLintPass};
use stiles_types::{DecoratedNode, Diagnostic, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(
///     conditional_assertion::RULE_ID.as_str(),
///     "lint.conditional-assertion"
/// );
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.conditional-assertion");

/// Flags an assertion inside a branch of a test
///
/// An assertion inside an `if let` or an arm of a `match` runs only when
/// the value has the shape that the branch expects. When the code under
/// test returns another shape, the assertion does not run, and the test
/// passes. So a test unwraps first and asserts after. It takes the value
/// with `.expect()` in its Act step, so that the wrong shape fails the
/// test. Then it asserts on the value outside any branch.
///
/// The rule reports an `assert!`, an `assert_eq!`, or an `assert_ne!`, and
/// the `debug_` form of each, in one of these:
///
/// - a branch of an `if` or an `if let`, its `else` included
/// - an arm of a `match`
/// - the body of a `while let`
///
/// The rule holds every test to that shape, so it reports an assertion in
/// any branch. That includes a branch whose other branches all panic or
/// all assert, and the one arm of a `match` that only destructures.
///
/// A `for` loop stays, because a loop over a literal table of cases always
/// runs. Such a table is how one test checks many cases. A `while` without
/// a `let` and a `loop` stay too, because they match no shape.
///
/// The rule reads only the body of a test function. A test is a function
/// with an attribute whose last path segment is `test`, so `#[test]` and
/// `#[tokio::test]` count alike. A helper that the test calls is not read,
/// also when the test calls it inside a branch. A function or another item
/// inside the test body is not part of the test either. An assertion inside
/// the argument of another macro, such as `proptest!`, is invisible to the
/// rule, because tree-sitter does not parse it as code.
///
/// # Examples
///
/// ```text
/// // DON'T
/// #[test]
/// fn find_user_with_known_name_returns_age() {
///     let store = store();
///
///     let result = find_user(&store, "alice");
///
///     if let Ok(user) = result {
///         assert_eq!(user.age, 30);
///     }
/// }
///
/// // DO
/// #[test]
/// fn find_user_with_known_name_returns_age() {
///     let store = store();
///
///     let user = find_user(&store, "alice").expect("find a known user");
///
///     assert_eq!(user.age, 30);
/// }
/// ```
///
/// ```
/// use conditional_assertion::ConditionalAssertion;
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
///
/// let tree = parse(
///     "#[test]\nfn t() { if let Some(x) = f() { assert!(x); } }",
///     Language::Rust,
/// );
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(ConditionalAssertion));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct ConditionalAssertion;

impl RustLintPass for ConditionalAssertion {
    fn check_function_item(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let is_test = attribute::outer(node)
            .iter()
            .any(|attribute| attribute::name(attribute) == Some("test"));
        if !is_test {
            return Vec::new();
        }
        let Some(body) = node.child_by_field_name("body") else {
            return Vec::new();
        };

        let mut findings = Vec::new();
        walk(&body, None, &mut findings);
        findings
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for ConditionalAssertion {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::none()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [ConditionalAssertion]];

/// The construct whose branch holds an assertion
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum Branch {
    /// A branch of an `if` without a `let` in its conditions
    If,
    /// A branch of an `if` with a `let` in one of its conditions
    IfLet,
    /// An arm of a `match`
    Match,
    /// The body of a `while let`
    WhileLet,
}

impl Branch {
    /// Returns the message of a finding in this branch
    ///
    /// Every message states the same rule. An `if let` and a `match` choose
    /// a branch by the shape of a value, so their fix is to take the value.
    /// A plain `if` checks no shape, and a `while let` can see many values,
    /// so each gets a fix of its own.
    fn message(self) -> String {
        let (place, fix) = match self {
            Branch::If => (
                "an `if`",
                "decide the expected value before the assertion, and assert once after the `if`",
            ),
            Branch::IfLet => ("an `if let`", TAKE_THE_VALUE),
            Branch::Match => ("a `match` arm", TAKE_THE_VALUE),
            Branch::WhileLet => (
                "a `while let`",
                "collect the values in the Act step and compare them whole with `assert_eq!`",
            ),
        };
        format!("assertion inside {place}; {RULE}: {fix}")
    }
}

/// The rule that every finding states
const RULE: &str = "assertions belong after a branch, not inside it";

/// The fix for an assertion in a branch that matches the shape of a value
const TAKE_THE_VALUE: &str = "take the value with `.expect()` or `let … else { panic!(…) }` in \
                              the Act step, so that the wrong shape fails the test";

/// The assertion macros that the rule reports, each also in its `debug_`
/// form
const ASSERTIONS: [&str; 3] = ["assert", "assert_eq", "assert_ne"];

/// Visits each named child of `node`, in source order
///
/// `branch` is the innermost construct around `node` that only runs it in
/// one of its branches, or [`None`] when `node` always runs.
///
/// [`None`]: std::option::Option::None
fn walk(node: &DecoratedNode<'_>, branch: Option<Branch>, findings: &mut Vec<Diagnostic>) {
    for child in node.named_children() {
        visit(&child, branch, findings);
    }
}

/// Reports each assertion at or under `node` that stands in a branch
///
/// The walk does not enter the arguments of a macro, which tree-sitter
/// leaves as tokens. It does not enter an item either, because an item is
/// not part of the test body.
fn visit(node: &DecoratedNode<'_>, branch: Option<Branch>, findings: &mut Vec<Diagnostic>) {
    let kind = node.kind();
    match kind {
        "macro_invocation" => {
            if let Some(branch) = branch
                && is_assertion(node)
            {
                findings.push(finding(node, branch));
            }
        }
        "if_expression" => visit_if(node, branch, findings),
        "match_expression" => visit_match(node, branch, findings),
        "while_expression" => visit_while(node, branch, findings),
        _ if kind.ends_with("_item") => {}
        _ => walk(node, branch, findings),
    }
}

/// Visits an `if` with each `else if` and the `else` after it
///
/// Each branch of the chain is a branch, the `else` included. The chain is
/// an `if let` when any of its conditions holds a `let`. The walk does not
/// report the conditions, so they keep the branch around the chain.
fn visit_if(node: &DecoratedNode<'_>, outer: Option<Branch>, findings: &mut Vec<Diagnostic>) {
    let mut links = vec![*node];
    let mut otherwise = None;
    let mut current = *node;
    while let Some(next) = current
        .child_by_field_name("alternative")
        .and_then(|clause| else_body(&clause))
    {
        if next.kind() != "if_expression" {
            otherwise = Some(next);
            break;
        }
        links.push(next);
        current = next;
    }

    let conditions: Vec<_> = links
        .iter()
        .filter_map(|link| link.child_by_field_name("condition"))
        .collect();
    let construct = match conditions.iter().any(has_let) {
        true => Branch::IfLet,
        false => Branch::If,
    };

    for link in &links {
        if let Some(condition) = link.child_by_field_name("condition") {
            visit(&condition, outer, findings);
        }
        if let Some(consequence) = link.child_by_field_name("consequence") {
            visit(&consequence, Some(construct), findings);
        }
    }
    if let Some(otherwise) = otherwise {
        visit(&otherwise, Some(construct), findings);
    }
}

/// Visits a `match`, whose every arm is a branch
///
/// The scrutinee always runs, so it keeps the branch around the `match`.
fn visit_match(node: &DecoratedNode<'_>, outer: Option<Branch>, findings: &mut Vec<Diagnostic>) {
    if let Some(value) = node.child_by_field_name("value") {
        visit(&value, outer, findings);
    }
    if let Some(arms) = node.child_by_field_name("body") {
        walk(&arms, Some(Branch::Match), findings);
    }
}

/// Visits a `while`, whose body a `while let` runs only while its pattern
/// matches
///
/// A `while` without a `let` keeps the branch around it, as a `for` loop
/// does.
fn visit_while(node: &DecoratedNode<'_>, outer: Option<Branch>, findings: &mut Vec<Diagnostic>) {
    let condition = node.child_by_field_name("condition");
    let inner = match condition.as_ref().is_some_and(has_let) {
        true => Some(Branch::WhileLet),
        false => outer,
    };

    if let Some(condition) = condition {
        visit(&condition, outer, findings);
    }
    if let Some(body) = node.child_by_field_name("body") {
        visit(&body, inner, findings);
    }
}

/// Returns the block or the `if` that an `else` clause holds
fn else_body<'a>(clause: &DecoratedNode<'a>) -> Option<DecoratedNode<'a>> {
    clause
        .named_children()
        .into_iter()
        .find(|child| child.kind() == "block" || child.kind() == "if_expression")
}

/// Returns whether a condition holds a `let`, as `if let` and a let chain do
fn has_let(condition: &DecoratedNode<'_>) -> bool {
    condition.kind() == "let_condition" || condition.kind() == "let_chain"
}

/// Returns whether `invocation` calls an assertion that the rule reports
fn is_assertion(invocation: &DecoratedNode<'_>) -> bool {
    macro_name(invocation)
        .map(|name| name.strip_prefix("debug_").unwrap_or(name))
        .is_some_and(|name| ASSERTIONS.contains(&name))
}

/// Returns the last segment of the path of the macro that `invocation`
/// calls, such as `assert_eq` for `std::assert_eq!`
fn macro_name<'a>(invocation: &DecoratedNode<'a>) -> Option<&'a str> {
    let path = invocation.child_by_field_name("macro")?;
    match path.kind() {
        "identifier" => Some(path.text()),
        "scoped_identifier" => path.child_by_field_name("name").map(|name| name.text()),
        _ => None,
    }
}

/// Returns the finding for the assertion `invocation` in `branch`
fn finding(invocation: &DecoratedNode<'_>, branch: Branch) -> Diagnostic {
    Diagnostic::builder()
        .rule_id(RULE_ID)
        .severity(Severity::Error)
        .message(branch.message())
        .span(invocation.span())
        .build()
}

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_testing::{assert_diagnostic, assert_no_diagnostics, execute, parse};
    use stiles_types::{Language, LintPass};

    use super::*;

    /// Runs the rule on `source`, which must parse without an error
    fn check(source: &str) -> Vec<Diagnostic> {
        let tree = parse(source, Language::Rust);
        assert!(!tree.root_node().has_error(), "{source}");
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(ConditionalAssertion))];

        execute(&tree, &mut passes)
    }

    /// Returns the source text that each finding points at, in order
    fn flagged(source: &str) -> Vec<&str> {
        check(source)
            .iter()
            .map(|diagnostic| {
                let span = diagnostic.span();
                &source[span.start()..span.end()]
            })
            .collect()
    }

    /// Returns a test function whose body is `body`
    fn in_test(body: &str) -> String {
        format!("#[test]\nfn t() {{\n{body}\n}}\n")
    }

    /// Returns the source text that each finding in a test with `body`
    /// points at, in order
    fn flagged_in_test(body: &str) -> Vec<String> {
        let source = in_test(body);
        flagged(&source).into_iter().map(String::from).collect()
    }

    #[test]
    fn assertion_after_a_branch_is_not_flagged() {
        let flagged = flagged_in_test("if let Some(x) = f() { g(x); }\nassert!(done);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_before_a_branch_is_not_flagged() {
        let flagged = flagged_in_test("assert!(ready);\nmatch r { Ok(v) => g(v), Err(_) => {} }");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_a_closure_inside_an_if_let_is_flagged() {
        let flagged = flagged_in_test(
            "items.iter().for_each(|item| if let Some(x) = item { assert!(x.ok()); });",
        );

        assert_eq!(flagged, ["assert!(x.ok())"]);
    }

    #[test]
    fn assertion_in_a_for_loop_is_not_flagged() {
        let flagged = flagged_in_test(
            "for (input, expected) in CASES {\n    assert_eq!(f(input), expected);\n}",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_a_helper_is_not_flagged() {
        let source = "fn helper(r: Result<u8, E>) {\n    if let Ok(v) = r {\n        \
                      assert_eq!(v, 1);\n    }\n}\n";

        assert_no_diagnostics(&check(source));
    }

    #[test]
    fn assertion_in_a_loop_is_not_flagged() {
        let flagged = flagged_in_test("loop {\n    assert!(a);\n    break;\n}");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_a_macro_argument_is_not_read() {
        let flagged = flagged_in_test("let _ = vec![if let Some(x) = f() { assert!(x) }];");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_a_match_arm_block_is_flagged() {
        let flagged = flagged_in_test(
            "match result {\n    Ok(user) => {\n        assert_eq!(user.age, 30);\n    }\n    \
             Err(_) => {}\n}",
        );

        assert_eq!(flagged, ["assert_eq!(user.age, 30)"]);
    }

    #[test]
    fn assertion_in_a_match_arm_is_flagged() {
        let flagged = flagged_in_test(
            "match result {\n    Ok(user) => assert_eq!(user.age, 30),\n    Err(_) => {}\n}",
        );

        assert_eq!(flagged, ["assert_eq!(user.age, 30)"]);
    }

    #[test]
    fn assertion_in_a_match_guard_is_flagged() {
        let flagged = flagged_in_test(
            "match result {\n    Ok(v) if { assert!(v > 0); true } => g(v),\n    _ => {}\n}",
        );

        assert_eq!(flagged, ["assert!(v > 0)"]);
    }

    #[test]
    fn assertion_in_a_nested_function_is_not_read() {
        let flagged = flagged_in_test("fn helper() {\n    if c {\n        assert!(a);\n    }\n}");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_a_nested_impl_is_not_read() {
        let flagged =
            flagged_in_test("impl S {\n    fn f() {\n        if c { assert!(a); }\n    }\n}");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_a_panicking_match_nested_in_an_if_is_flagged() {
        let flagged = flagged_in_test(
            "if c {\n    match r {\n        Ok(v) => assert!(v),\n        Err(_) => panic!(),\n    \
             }\n}",
        );

        assert_eq!(flagged, ["assert!(v)"]);
    }

    #[test]
    fn assertion_in_a_while_is_not_flagged() {
        let flagged = flagged_in_test("while i < 3 {\n    assert!(i < 3);\n    i += 1;\n}");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_a_while_let_chain_is_flagged() {
        let flagged =
            flagged_in_test("while let Some(x) = it.next() && x > 0 {\n    assert!(x < 9);\n}");

        assert_eq!(flagged, ["assert!(x < 9)"]);
    }

    #[test]
    fn assertion_in_a_while_let_is_flagged() {
        let flagged = flagged_in_test("while let Some(x) = it.next() {\n    assert!(x > 0);\n}");

        assert_eq!(flagged, ["assert!(x > 0)"]);
    }

    #[test]
    fn assertion_in_an_else_after_a_comment_is_flagged() {
        let flagged = flagged_in_test(
            "if let Some(x) = f() {\n    g(x);\n} else /* none */ {\n    assert!(a);\n}",
        );

        assert_eq!(flagged, ["assert!(a)"]);
    }

    #[test]
    fn assertion_in_an_else_branch_is_flagged() {
        let flagged =
            flagged_in_test("if let Some(x) = f() {\n    g(x);\n} else {\n    assert!(a);\n}");

        assert_eq!(flagged, ["assert!(a)"]);
    }

    #[test]
    fn assertion_in_an_else_if_branch_is_flagged() {
        let flagged = flagged_in_test(
            "if a {\n    g();\n} else if b {\n    assert!(c);\n} else {\n    h();\n}",
        );

        assert_eq!(flagged, ["assert!(c)"]);
    }

    #[test]
    fn assertion_in_an_else_whose_if_panics_is_flagged() {
        let flagged = flagged_in_test(
            "if let Err(e) = r {\n    panic!(\"{e}\");\n} else {\n    assert!(a);\n}",
        );

        assert_eq!(flagged, ["assert!(a)"]);
    }

    #[test]
    fn assertion_in_an_if_is_flagged() {
        let flagged =
            flagged_in_test("if result.is_ok() {\n    assert_eq!(result.unwrap(), 1);\n}");

        assert_eq!(flagged, ["assert_eq!(result.unwrap(), 1)"]);
    }

    #[test]
    fn assertion_in_an_if_let_chain_is_flagged() {
        let flagged = flagged_in_test("if let Some(x) = f() && x > 1 {\n    assert!(x < 9);\n}");

        assert_eq!(flagged, ["assert!(x < 9)"]);
    }

    #[test]
    fn assertion_in_an_if_let_is_flagged() {
        let flagged =
            flagged_in_test("if let Ok(user) = result {\n    assert_eq!(user.age, 30);\n}");

        assert_eq!(flagged, ["assert_eq!(user.age, 30)"]);
    }

    #[test]
    fn assertion_in_every_arm_is_flagged() {
        let flagged = flagged_in_test(
            "for side in SIDES {\n    match side {\n        Side::Top => assert_eq!(y, 1),\n        \
             Side::Bottom => assert_eq!(y, 2),\n    }\n}",
        );

        assert_eq!(flagged, ["assert_eq!(y, 1)", "assert_eq!(y, 2)"]);
    }

    #[test]
    fn assertion_in_the_condition_of_a_while_let_is_not_flagged() {
        let flagged =
            flagged_in_test("while let Some(x) = { assert!(a); it.next() } {\n    g(x);\n}");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_the_condition_of_an_if_is_not_flagged() {
        let flagged = flagged_in_test("if { assert!(a); b } {\n    g();\n}");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_the_scrutinee_of_a_match_is_not_flagged() {
        let flagged =
            flagged_in_test("match { assert!(a); r } {\n    Ok(v) => g(v),\n    Err(_) => {}\n}");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_whose_else_bails_is_flagged() {
        let source = "#[test]\nfn t() -> anyhow::Result<()> {\n    if let Ok(v) = r {\n        \
                      assert!(v);\n    } else {\n        bail!(\"no value\");\n    }\n    Ok(())\n}\n";

        assert_eq!(flagged(source), ["assert!(v)"]);
    }

    #[test]
    fn assertion_whose_else_panics_is_flagged() {
        let flagged = flagged_in_test(
            "if let Ok(v) = r {\n    assert_eq!(v, 1);\n} else {\n    panic!(\"no value\");\n}",
        );

        assert_eq!(flagged, ["assert_eq!(v, 1)"]);
    }

    #[test]
    fn assertion_whose_other_arm_returns_an_error_is_flagged() {
        let source = "#[test]\nfn t() -> Result<(), E> {\n    match r {\n        Ok(v) => assert!(v),\n        \
                      Err(e) => return Err(e.into()),\n    }\n    Ok(())\n}\n";

        assert_eq!(flagged(source), ["assert!(v)"]);
    }

    #[test]
    fn assertion_whose_other_arms_panic_is_flagged() {
        let flagged = flagged_in_test(
            "match r {\n    Ok(v) => assert_eq!(v, 1),\n    Err(Kind::A) => panic!(\"a\"),\n    \
             Err(_) => unreachable!(),\n}",
        );

        assert_eq!(flagged, ["assert_eq!(v, 1)"]);
    }

    #[test]
    fn assertion_with_a_similar_name_is_not_flagged() {
        let flagged = flagged_in_test(
            "if c {\n    assert_matches!(a, Some(_));\n    assertion!(a);\n    asserted(a);\n    \
             reassert!(a);\n}",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn attribute_named_like_test_does_not_mark_the_function() {
        let source =
            "#[test_case(1)]\n#[cfg(test)]\nfn t() {\n    if c {\n        assert!(a);\n    }\n}\n";

        assert_no_diagnostics(&check(source));
    }

    #[test]
    fn debug_assertion_is_flagged() {
        let flagged = flagged_in_test(
            "if c {\n    debug_assert!(a);\n    debug_assert_eq!(a, b);\n    debug_assert_ne!(a, b);\n}",
        );

        assert_eq!(
            flagged,
            [
                "debug_assert!(a)",
                "debug_assert_eq!(a, b)",
                "debug_assert_ne!(a, b)"
            ]
        );
    }

    #[test]
    fn diagnostic_carries_the_rule_and_the_advice() {
        let diagnostics = check(&in_test("if let Some(x) = f() {\n    assert!(x);\n}"));

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.conditional-assertion")
            .has_severity(Severity::Error)
            .message_contains(
                "take the value with `.expect()` or `let … else { panic!(…) }` in the Act step, so that \
             the wrong shape fails the test",
            );
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        check(source)
    }

    #[test]
    fn documented_example_is_flagged() {
        let pair = example_pair::ExamplePair::read(include_str!("lib.rs"));

        pair.assert_example(run_documented);
    }

    #[test]
    fn documented_fix_is_not_flagged() {
        let pair = example_pair::ExamplePair::read(include_str!("lib.rs"));

        let diagnostics = run_documented(pair.fix());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn each_assertion_in_a_branch_is_flagged() {
        let flagged = flagged_in_test("if c {\n    assert!(a);\n    assert_ne!(b, 1);\n}");

        assert_eq!(flagged, ["assert!(a)", "assert_ne!(b, 1)"]);
    }

    #[test]
    fn function_without_test_attribute_is_not_flagged() {
        let source = "fn t() {\n    if let Some(x) = f() {\n        assert!(x);\n    }\n}\n";

        assert_no_diagnostics(&check(source));
    }

    #[test]
    fn message_in_a_match_asks_to_take_the_value() {
        let diagnostics = check(&in_test(
            "match r {\n    Ok(v) => assert!(v),\n    Err(_) => {}\n}",
        ));

        assert_diagnostic(&diagnostics[0]).message_contains(
            "take the value with `.expect()` or `let … else { panic!(…) }` in the Act step, so that \
             the wrong shape fails the test",
        );
    }

    #[test]
    fn message_in_a_match_refers_to_the_arm() {
        let diagnostics = check(&in_test(
            "match r {\n    Ok(v) => assert!(v),\n    Err(_) => {}\n}",
        ));

        assert_diagnostic(&diagnostics[0]).message_contains("assertion inside a `match` arm;");
    }

    #[test]
    fn message_in_a_while_let_asks_to_collect_the_values() {
        let diagnostics = check(&in_test(
            "while let Some(x) = it.next() {\n    assert!(x);\n}",
        ));

        assert_diagnostic(&diagnostics[0]).message_contains(
            "collect the values in the Act step and compare them whole with `assert_eq!`",
        );
    }

    #[test]
    fn message_in_a_while_let_refers_to_the_loop() {
        let diagnostics = check(&in_test("while let Some(x) = f() {\n    assert!(x);\n}"));

        assert_diagnostic(&diagnostics[0]).message_contains("assertion inside a `while let`;");
    }

    #[test]
    fn message_in_an_else_of_an_if_let_refers_to_the_if_let() {
        let diagnostics = check(&in_test(
            "if let Some(x) = f() {\n    g(x);\n} else {\n    assert!(a);\n}",
        ));

        assert_diagnostic(&diagnostics[0]).message_contains("assertion inside an `if let`;");
    }

    #[test]
    fn message_in_an_if_asks_to_assert_after_it() {
        let diagnostics = check(&in_test(
            "if cfg!(windows) {\n    assert_eq!(SEPARATOR, '\\\\');\n}",
        ));

        assert_diagnostic(&diagnostics[0]).message_contains(
            "decide the expected value before the assertion, and assert once after the `if`",
        );
    }

    #[test]
    fn message_in_an_if_let_refers_to_the_if_let() {
        let diagnostics = check(&in_test("if let Some(x) = f() {\n    assert!(x);\n}"));

        assert_diagnostic(&diagnostics[0]).message_contains("assertion inside an `if let`;");
    }

    #[test]
    fn message_in_an_if_refers_to_the_if() {
        let diagnostics = check(&in_test("if c {\n    assert!(a);\n}"));

        assert_diagnostic(&diagnostics[0]).message_contains("assertion inside an `if`;");
    }

    #[test]
    fn message_in_an_if_with_a_let_in_an_else_if_refers_to_the_if_let() {
        let diagnostics = check(&in_test(
            "if c {\n    assert!(a);\n} else if let Some(x) = f() {\n    g(x);\n}",
        ));

        assert_diagnostic(&diagnostics[0]).message_contains("assertion inside an `if let`;");
    }

    #[test]
    fn message_of_the_inner_branch_wins() {
        let diagnostics = check(&in_test(
            "if c {\n    match r {\n        Ok(v) => assert!(v),\n        Err(_) => {}\n    }\n}",
        ));

        assert_diagnostic(&diagnostics[0]).message_contains("assertion inside a `match` arm;");
    }

    #[test]
    fn message_states_the_rule() {
        let diagnostics = check(&in_test("if c {\n    assert!(a);\n}"));

        assert_diagnostic(&diagnostics[0])
            .message_contains("assertions belong after a branch, not inside it: ");
    }

    #[test]
    fn qualified_assertion_is_flagged() {
        let flagged = flagged_in_test("if c {\n    std::assert_ne!(a, b);\n}");

        assert_eq!(flagged, ["std::assert_ne!(a, b)"]);
    }

    #[test]
    fn runtime_test_attribute_marks_the_function() {
        let source = "#[tokio::test(flavor = \"multi_thread\")]\nasync fn t() {\n    if c {\n        \
                      assert!(a);\n    }\n}\n";

        assert_eq!(flagged(source), ["assert!(a)"]);
    }

    #[test]
    fn single_arm_match_is_flagged() {
        let flagged = flagged_in_test("match pair {\n    (a, b) => assert_eq!(a, b),\n}");

        assert_eq!(flagged, ["assert_eq!(a, b)"]);
    }

    #[test]
    fn test_in_a_test_module_is_flagged() {
        let source = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        \
                      if let Some(x) = f() {\n            assert!(x);\n        }\n    }\n}\n";

        assert_eq!(flagged(source), ["assert!(x)"]);
    }

    #[test]
    fn test_inside_a_test_body_is_read_on_its_own() {
        let flagged = flagged_in_test(
            "#[test]\nfn inner() {\n    if c {\n        assert!(a);\n    }\n}\nassert!(b);",
        );

        assert_eq!(flagged, ["assert!(a)"]);
    }

    #[test]
    fn trait_auto_branch() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<Branch>();
    }

    #[test]
    fn trait_auto_conditional_assertion() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<ConditionalAssertion>();
    }
}
