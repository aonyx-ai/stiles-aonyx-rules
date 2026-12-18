#[cfg(feature = "plugin")]
use stiles_rust::ReadsTestCode as _;
use stiles_rust::decorations::{DefinitionKind, Resolution};
use stiles_rust::{RuleId, RustLintPass, is_test_code};
use stiles_types::{DecoratedNode, Diagnostic, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(test_only_branch::RULE_ID.as_str(), "lint.test-only-branch");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.test-only-branch");

/// Flags shipped code that branches on whether it runs under test
///
/// A `cfg!(test)` in shipped code makes the code behave one way under test
/// and another way in production. The test then checks the branch that
/// never ships. Production code should not know that it runs under test. A
/// test reaches the real code through a fake that the code takes as a
/// parameter, such as a clock.
///
/// The rule reports a `cfg!` whose predicate refers to `test`, such as
/// `cfg!(test)`, `cfg!(not(test))`, or `cfg!(any(test, feature = "testing"))`.
/// A `cfg!` counts when its `Resolution` decoration identifies the built-in
/// macro of `core`, which `std` re-exports. A `macro_rules!` with the same
/// name resolves to itself instead, and a name without the decoration keeps
/// the rule silent.
///
/// The rule also reports a `#[cfg]` that refers to `test` on a statement or
/// an expression in a block, such as `#[cfg(test)] seed();` in a function.
/// That is the same branch in the form of an attribute. A `#[cfg]` on an
/// item is how Rust declares a test module or a helper for tests. So the
/// rule leaves `#[cfg(test)] mod tests` and `#[cfg(test)] fn helper()`
/// alone, also in a block. It leaves `#[cfg(not(test))]` on an item alone
/// too. Such an item can be the other half of an item that replaces it
/// under test, and telling that pair from a helper needs judgment. It can
/// also be an item that only a build without the test harness needs, such
/// as the `#[panic_handler]` of a `no_std` crate. A macro call in a block
/// can expand to an item, so the rule leaves a `#[cfg]` on a macro call
/// alone. A `cfg_attr` adds an attribute and keeps the code, so it is no
/// branch.
///
/// A match arm and a field of a struct expression are neither a statement
/// nor an expression in a block. So a `#[cfg]` on them stays. Such an arm
/// or field usually serves a variant or a field that a `#[cfg(test)]` on
/// an item declares.
///
/// A predicate refers to `test` when the word `test` stands in it at any
/// depth. A string such as `feature = "test"` does not count.
///
/// The rule skips test code, which the Rust provider marks with the
/// `TestCode` decoration, such as a test function or a `cfg(test)` module.
/// A file is test code too when its kinds are only integration tests and
/// benches. Code inside a macro argument or a macro body is invisible to
/// the rule. Tree-sitter does not parse it as code, and the provider
/// resolves no name in it.
///
/// # Examples
///
/// ```text
/// // DON'T
/// pub fn expired(&self) -> Vec<SessionId> {
///     if cfg!(test) {
///         return Vec::new();
///     }
///     self.expired_at(SystemTime::now())
/// }
///
/// // DO
/// pub fn expired(&self, clock: &impl Clock) -> Vec<SessionId> {
///     self.expired_at(clock.now())
/// }
/// ```
///
/// The rule reads what each macro name resolves to, which the Rust provider
/// attaches as decorations. This example attaches it by hand.
///
/// ```
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, Resolution, TypePath};
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
/// use test_only_branch::TestOnlyBranch;
///
/// let mut tree = parse("fn f() -> bool { cfg!(test) }", Language::Rust);
/// let function = tree.root_node().named_child(0).unwrap();
/// let call = function.child_by_field_name("body").unwrap().named_child(0).unwrap();
/// let name = call.child_by_field_name("macro").unwrap().id();
/// let cfg = Resolution::builder()
///     .kind(DefinitionKind::Macro)
///     .origin(DefinitionOrigin::OtherCrate)
///     .krate("core")
///     .path(TypePath::builder().krate("core").modules(["macros", "builtin"]).name("cfg").build())
///     .build();
/// tree.decorations_mut().insert(name, cfg);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(TestOnlyBranch));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct TestOnlyBranch;

impl RustLintPass for TestOnlyBranch {
    fn check_macro_invocation(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let is_builtin_cfg = node
            .child_by_field_name("macro")
            .and_then(|name| name.decoration::<Resolution>())
            .is_some_and(resolves_to_builtin_cfg);
        let on_test = node
            .named_children()
            .iter()
            .any(|child| child.kind() == "token_tree" && refers_to_test(child));
        if !is_builtin_cfg || !on_test {
            return Vec::new();
        }

        report(node, format!("`cfg!` on `test` {CONSEQUENCE}; {ADVICE}"))
    }

    fn check_attribute_item(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let in_a_block = node.parent().is_some_and(|parent| parent.kind() == "block");
        let on_test = node.named_child(0).is_some_and(|attribute| {
            attribute::path(&attribute) == Some("cfg")
                && attribute
                    .child_by_field_name("arguments")
                    .is_some_and(|predicate| refers_to_test(&predicate))
        });
        let on_code = attributed(node).is_some_and(|target| is_statement_or_expression(&target));
        if !in_a_block || !on_test || !on_code {
            return Vec::new();
        }

        report(
            node,
            format!("`#[cfg]` on `test` in a block {CONSEQUENCE}; {ADVICE}"),
        )
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for TestOnlyBranch {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<Resolution>().and_test_code()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [TestOnlyBranch]];

/// What a branch on a test build does to the code that holds it
const CONSEQUENCE: &str = "makes shipped code behave one way under test and another in production";

/// The fix that every finding asks for
const ADVICE: &str =
    "pass the behavior in, such as a clock or a fake, instead of branching on the build";

/// Returns whether `resolution` identifies the built-in `cfg!` of `core`
///
/// The standard library re-exports it, so `std::cfg!` resolves to `core`
/// as well.
fn resolves_to_builtin_cfg(resolution: &Resolution) -> bool {
    resolution.kind() == DefinitionKind::Macro
        && resolution
            .path()
            .is_some_and(|path| path.krate() == "core" && path.name() == "cfg")
}

/// Returns whether the predicate in `tree` refers to the `test` option
///
/// The walk descends into nested groups, so `not(test)` and
/// `any(test, unix)` refer to it. A string such as `feature = "test"` holds
/// no identifier, so it does not.
fn refers_to_test(tree: &DecoratedNode<'_>) -> bool {
    tree.named_children()
        .iter()
        .any(|child| match child.kind() {
            "identifier" => child.text() == "test",
            "token_tree" => refers_to_test(child),
            _ => false,
        })
}

/// Returns the node that the attribute `item` applies to
///
/// The attributes of a statement are its siblings in the tree, so the walk
/// goes forward past further attributes and comments.
fn attributed<'a>(item: &DecoratedNode<'a>) -> Option<DecoratedNode<'a>> {
    let mut next = item.next_named_sibling();
    while let Some(sibling) = next {
        match sibling.kind() {
            "attribute_item" | "line_comment" | "block_comment" => {}
            _ => return Some(sibling),
        }
        next = sibling.next_named_sibling();
    }
    None
}

/// Returns whether `node`, which stands in a block, is a statement or an
/// expression rather than an item
///
/// A macro call can expand to an item, so it counts only inside a block
/// expression or another expression.
fn is_statement_or_expression(node: &DecoratedNode<'_>) -> bool {
    match node.kind() {
        "expression_statement" => node
            .named_child(0)
            .is_some_and(|expression| expression.kind() != "macro_invocation"),
        "let_declaration" => true,
        "associated_type"
        | "const_item"
        | "empty_statement"
        | "enum_item"
        | "extern_crate_declaration"
        | "foreign_mod_item"
        | "function_item"
        | "function_signature_item"
        | "impl_item"
        | "inner_attribute_item"
        | "macro_definition"
        | "macro_invocation"
        | "mod_item"
        | "static_item"
        | "struct_item"
        | "trait_item"
        | "type_item"
        | "union_item"
        | "use_declaration"
        | "ERROR" => false,
        _ => true,
    }
}

/// Returns the finding for `node`, unless it sits in test code
fn report(node: &DecoratedNode<'_>, message: String) -> Vec<Diagnostic> {
    if is_test_code(node) {
        return Vec::new();
    }

    vec![
        Diagnostic::builder()
            .rule_id(RULE_ID)
            .severity(Severity::Error)
            .message(message)
            .span(node.span())
            .build(),
    ]
}

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::{DefinitionOrigin, TargetKind, TypePath};
    use stiles_testing::{assert_diagnostic, execute, parse_at};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// The path the tests give a file the rule checks
    const LIBRARY: &str = "/work/project/crates/session/src/store.rs";

    /// Returns what the provider attaches to a name of the item that `path` spells
    ///
    /// The path spells the crate, the modules, and the name, as
    /// `core::macros::builtin::cfg`. The crate `sample` is the checked one.
    fn defined(kind: DefinitionKind, path: &str) -> Resolution {
        let segments: Vec<&str> = path.split("::").collect();
        let [krate, modules @ .., name] = segments.as_slice() else {
            panic!("the path `{path}` should hold a crate and an item");
        };
        let origin = match *krate {
            "sample" => DefinitionOrigin::SameCrate,
            _ => DefinitionOrigin::OtherCrate,
        };
        Resolution::builder()
            .kind(kind)
            .origin(origin)
            .krate(krate)
            .path(
                TypePath::builder()
                    .krate(krate)
                    .modules(modules.iter().copied())
                    .name(name)
                    .build(),
            )
            .build()
    }

    /// Returns what the provider attaches to a name of the built-in `cfg!`
    fn builtin_cfg() -> Resolution {
        defined(DefinitionKind::Macro, "core::macros::builtin::cfg")
    }

    /// Returns the spellings of `cfg!` that every test resolves
    fn standard_names() -> Vec<(&'static str, Resolution)> {
        vec![
            ("cfg", builtin_cfg()),
            ("std::cfg", builtin_cfg()),
            ("core::cfg", builtin_cfg()),
        ]
    }

    /// Attaches each resolution to every macro name in `tree` that `names` spells
    ///
    /// The provider resolves no token inside a macro call, so the walk
    /// skips token trees.
    fn resolve(tree: &mut DecoratedTree, names: &[(&str, Resolution)]) {
        let mut found = Vec::new();
        collect_names(&tree.root_node(), names, &mut found);
        for (id, resolution) in found {
            tree.decorations_mut().insert(id, resolution);
        }
    }

    /// Collects the id and the resolution of each macro name below `node`
    /// that `names` spells
    fn collect_names(
        node: &DecoratedNode<'_>,
        names: &[(&str, Resolution)],
        found: &mut Vec<(usize, Resolution)>,
    ) {
        if node.kind() == "token_tree" {
            return;
        }
        if node.kind() == "macro_invocation"
            && let Some(name) = node.child_by_field_name("macro")
            && let Some((_, resolution)) = names
                .iter()
                .rev()
                .find(|(spelling, _)| *spelling == name.text())
        {
            found.push((name.id(), resolution.clone()));
        }
        for child in node.named_children() {
            collect_names(&child, names, found);
        }
    }

    /// Returns the messages the rule reports for `source`, with `names`
    /// resolved on top of the standard names and `attach` applied
    ///
    /// A spelling in `names` replaces the standard resolution of that spelling.
    fn messages_with(
        source: &str,
        names: &[(&str, Resolution)],
        attach: impl FnOnce(&mut DecoratedTree),
    ) -> Vec<String> {
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        let mut all = standard_names();
        all.extend(names.iter().cloned());
        resolve(&mut tree, &all);
        attach(&mut tree);
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(TestOnlyBranch))];
        execute(&tree, &mut passes)
            .iter()
            .map(|diagnostic| diagnostic.message().to_owned())
            .collect()
    }

    /// Returns the messages the rule reports for `source`, which resolves
    /// only the standard names
    fn messages(source: &str) -> Vec<String> {
        messages_with(source, &[], |_| {})
    }

    /// Returns the messages the rule reports for `source`, after `attach`
    /// adds what the provider knows of test code and targets
    fn messages_attaching(source: &str, attach: impl FnOnce(&mut DecoratedTree)) -> Vec<String> {
        messages_with(source, &[], attach)
    }

    /// Returns the messages the rule reports for `source`, with `names`
    /// resolved on top of the standard names
    fn messages_resolving(source: &str, names: &[(&str, Resolution)]) -> Vec<String> {
        messages_with(source, names, |_| {})
    }

    /// Returns the diagnostics the rule reports for `source`, which
    /// resolves only the standard names
    fn diagnostics(source: &str) -> Vec<Diagnostic> {
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        resolve(&mut tree, &standard_names());
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(TestOnlyBranch))];
        execute(&tree, &mut passes)
    }

    /// The finding text for a `cfg!` on `test`
    const MACRO_MESSAGE: &str = "`cfg!` on `test` makes shipped code behave one way under test and another in production; pass the behavior in, such as a clock or a fake, instead of branching on the build";

    /// The finding text for a `#[cfg]` on `test` in a block
    const ATTRIBUTE_MESSAGE: &str = "`#[cfg]` on `test` in a block makes shipped code behave one way under test and another in production; pass the behavior in, such as a clock or a fake, instead of branching on the build";

    #[test]
    fn bare_cfg_in_a_block_is_not_flagged() {
        let messages = messages("fn f() {\n    #[cfg]\n    seed();\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_attr_on_test_in_a_block_is_not_flagged() {
        let messages =
            messages("fn f() {\n    #[cfg_attr(test, allow(unused))]\n    let x = 1;\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_in_a_cfg_test_module_is_not_flagged() {
        let source = "#[cfg(test)]\nmod tests {\n    fn helper() -> bool { cfg!(test) }\n}";

        let messages = messages_attaching(source, |tree| test_decorations::mark(tree, "mod tests"));

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_in_a_const_is_flagged() {
        let messages = messages("const UNDER_TEST: bool = cfg!(test);");

        assert_eq!(messages, vec![MACRO_MESSAGE]);
    }

    #[test]
    fn cfg_macro_in_a_library_file_is_flagged() {
        let source = "fn helper() -> bool { cfg!(test) }";

        let messages = messages_attaching(source, |tree| {
            test_decorations::target(tree, [TargetKind::Library]);
        });

        assert_eq!(messages, vec![MACRO_MESSAGE]);
    }

    #[test]
    fn cfg_macro_in_a_test_file_is_not_flagged() {
        let source = "fn helper() -> bool { cfg!(test) }";

        let messages = messages_attaching(source, test_decorations::enclose_file);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_in_a_test_function_is_not_flagged() {
        let source = "#[test]\nfn works() {\n    if cfg!(test) {\n        run();\n    }\n}";

        let messages = messages_attaching(source, |tree| test_decorations::mark(tree, "fn works"));

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_in_an_integration_test_is_not_flagged() {
        let source = "fn helper() -> bool { cfg!(test) }";

        let messages = messages_attaching(source, |tree| {
            test_decorations::target(tree, [TargetKind::IntegrationTest]);
        });

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_inside_another_macro_is_not_flagged() {
        let messages = messages("fn f() { assert!(!cfg!(test)); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_of_a_local_macro_is_not_flagged() {
        let source = "macro_rules! cfg { ($($t:tt)*) => { true }; }\nfn f() -> bool { cfg!(test) }";

        let messages = messages_resolving(
            source,
            &[("cfg", defined(DefinitionKind::Macro, "sample::cfg"))],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_of_a_non_macro_definition_is_not_flagged() {
        let messages = messages_resolving(
            "fn f() -> bool { cfg!(test) }",
            &[("cfg", defined(DefinitionKind::Function, "core::ffi::cfg"))],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_of_a_renamed_core_macro_is_not_flagged() {
        let source = "use core::assert as cfg;\nfn f() { cfg!(test); }";

        let messages = messages_resolving(
            source,
            &[(
                "cfg",
                defined(DefinitionKind::Macro, "core::macros::assert"),
            )],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_on_a_feature_named_test_is_not_flagged() {
        let messages = messages("fn f() -> bool { cfg!(feature = \"test\") }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_on_an_option_that_starts_with_test_is_not_flagged() {
        let messages = messages("fn f() -> bool { cfg!(test_utils) }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_on_any_with_test_is_flagged() {
        let messages = messages("fn f() -> bool { cfg!(any(test, feature = \"testing\")) }");

        assert_eq!(messages, vec![MACRO_MESSAGE]);
    }

    #[test]
    fn cfg_macro_on_debug_assertions_is_not_flagged() {
        let messages = messages("fn f() -> bool { cfg!(debug_assertions) }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_on_not_test_is_flagged() {
        let messages = messages("fn f() -> u8 { if cfg!(not(test)) { 1 } else { 2 } }");

        assert_eq!(messages, vec![MACRO_MESSAGE]);
    }

    #[test]
    fn cfg_macro_on_test_is_flagged() {
        let messages = messages("fn f() -> bool { cfg!(test) }");

        assert_eq!(messages, vec![MACRO_MESSAGE]);
    }

    #[test]
    fn cfg_macro_through_a_module_named_test_is_not_flagged() {
        let messages = messages_resolving(
            "fn f() -> bool { test::cfg!(unix) }",
            &[("test::cfg", builtin_cfg())],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_macro_through_std_is_flagged() {
        let messages = messages("fn f() -> bool { std::cfg!(test) }");

        assert_eq!(messages, vec![MACRO_MESSAGE]);
    }

    #[test]
    fn cfg_macro_without_a_resolution_is_not_flagged() {
        let messages = messages("fn f() -> bool { config::cfg!(test) }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_not_test_on_a_function_is_not_flagged() {
        let messages = messages("#[cfg(not(test))]\nfn now() -> Instant { Instant::now() }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_not_test_on_a_let_is_flagged() {
        let messages =
            messages("fn f() {\n    #[cfg(not(test))]\n    let delay = 30;\n    wait(delay);\n}");

        assert_eq!(messages, vec![ATTRIBUTE_MESSAGE]);
    }

    #[test]
    fn cfg_on_a_feature_in_a_block_is_not_flagged() {
        let messages = messages("fn f() {\n    #[cfg(feature = \"test\")]\n    seed();\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_at_the_end_of_a_block_is_not_flagged() {
        let messages = messages("fn f() {\n    run();\n    #[cfg(test)]\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_before_a_comment_is_flagged() {
        let source = "fn f() {\n    #[cfg(test)]\n    // Fixtures\n    seed();\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![ATTRIBUTE_MESSAGE]);
    }

    #[test]
    fn cfg_test_before_a_comment_on_an_item_is_not_flagged() {
        let source = "fn f() {\n    #[cfg(test)]\n    // Fixtures\n    fn seed() {}\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_before_another_attribute_is_flagged() {
        let source = "fn f() {\n    #[cfg(test)]\n    #[allow(unused)]\n    let x = 1;\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![ATTRIBUTE_MESSAGE]);
    }

    #[test]
    fn cfg_test_before_another_attribute_on_an_item_is_not_flagged() {
        let source = "fn f() {\n    #[cfg(test)]\n    #[allow(unused)]\n    fn seed() {}\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_module_is_not_flagged() {
        let source = "#[cfg(test)]\nmod tests {\n    fn helper() {}\n}";

        let messages = messages_attaching(source, |tree| test_decorations::mark(tree, "mod tests"));

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_a_block_expression_is_flagged() {
        let source = "fn f() {\n    #[cfg(test)]\n    {\n        seed!();\n    }\n    run();\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![ATTRIBUTE_MESSAGE]);
    }

    #[test]
    fn cfg_test_on_a_field_of_a_struct_expression_is_not_flagged() {
        let source = "fn f() -> Config {\n    Config {\n        a: 1,\n        #[cfg(test)]\n        b: 2,\n    }\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_a_macro_statement_is_not_flagged() {
        let messages = messages("fn f() {\n    #[cfg(test)]\n    fixtures!();\n    run();\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_a_match_arm_is_not_flagged() {
        let source = "fn f(m: u8) -> u8 {\n    match m {\n        #[cfg(test)]\n        1 => 5,\n        _ => 2,\n    }\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_a_statement_in_a_closure_is_flagged() {
        let source = "fn f() {\n    let g = || {\n        #[cfg(test)]\n        seed();\n    };\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![ATTRIBUTE_MESSAGE]);
    }

    #[test]
    fn cfg_test_on_a_statement_in_test_code_is_not_flagged() {
        let source = "#[test]\nfn works() {\n    #[cfg(test)]\n    seed();\n}";

        let messages = messages_attaching(source, |tree| test_decorations::mark(tree, "fn works"));

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_a_statement_is_flagged() {
        let messages = messages("fn f() {\n    #[cfg(test)]\n    seed();\n    run();\n}");

        assert_eq!(messages, vec![ATTRIBUTE_MESSAGE]);
    }

    #[test]
    fn cfg_test_on_a_struct_field_is_not_flagged() {
        let messages = messages("struct Clock {\n    #[cfg(test)]\n    frozen: bool,\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_a_tail_expression_is_flagged() {
        let messages = messages("fn f() {\n    run();\n    #[cfg(test)]\n    seed()\n}");

        assert_eq!(messages, vec![ATTRIBUTE_MESSAGE]);
    }

    #[test]
    fn cfg_test_on_a_tail_macro_call_is_not_flagged() {
        let messages = messages("fn f() {\n    run();\n    #[cfg(test)]\n    fixtures!()\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_a_use_in_a_body_is_not_flagged() {
        let messages =
            messages("fn f() {\n    #[cfg(test)]\n    use fixtures::seed;\n    run();\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_an_item_in_a_body_is_not_flagged() {
        let messages = messages("fn f() {\n    #[cfg(test)]\n    fn seed() {}\n    run();\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn cfg_test_on_code_that_does_not_parse_is_not_flagged() {
        let messages = messages("fn f() {\n    #[cfg(test)]\n    let = ;\n}");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn diagnostic_is_reported_once() {
        let diagnostics = diagnostics("fn f() -> bool { cfg!(test) }");

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn diagnostic_of_a_cfg_attribute_has_rule_id_severity_and_span() {
        let diagnostics = diagnostics("fn f() {\n    #[cfg(test)]\n    seed();\n}");

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.test-only-branch")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 13..25);
    }

    #[test]
    fn diagnostic_of_a_cfg_macro_has_rule_id_severity_and_span() {
        let diagnostics = diagnostics("fn f() -> bool { cfg!(test) }");

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.test-only-branch")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 17..27);
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        let mut tree = stiles_testing::parse(source, Language::Rust);
        resolve(&mut tree, &standard_names());
        execute(
            &tree,
            &mut [Box::new(RustLintPassAdapter::new(TestOnlyBranch))],
        )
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

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn reads_returns_the_resolution_the_target_and_the_test_code() {
        let reads = stiles_plugin::DeclaresRules::reads(&TestOnlyBranch);

        assert_eq!(
            reads,
            stiles_plugin::Reads::of::<Resolution>()
                .and::<stiles_rust::decorations::Target>()
                .and::<stiles_rust::decorations::TestCode>()
        );
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<TestOnlyBranch>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<TestOnlyBranch>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<TestOnlyBranch>();
    }
}
