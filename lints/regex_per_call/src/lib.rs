use std::iter::successors;

use stiles_rust::decorations::{Resolution, TypePath, TypePathRef};
use stiles_rust::{RuleId, RustLintPass};
use stiles_types::{DecoratedNode, Diagnostic, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(regex_per_call::RULE_ID.as_str(), "lint.regex-per-call");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.regex-per-call");

/// Flags a regex with a literal pattern that compiles each time its code runs
///
/// `Regex::new` compiles its pattern on every call. In a function that runs
/// per call, per request, or per item, the program compiles the same
/// pattern again and again. A literal pattern compiles once, in a `static`
/// that holds a `LazyLock`.
///
/// The rule reports a call to one of these functions whose pattern is a
/// string literal:
///
/// - `regex::Regex::new`
/// - `regex::bytes::Regex::new`
/// - `regex::RegexBuilder::new`
/// - `regex::bytes::RegexBuilder::new`
///
/// A pattern that the program builds at runtime, such as one from
/// `format!`, does not count, because no `static` can hold it.
///
/// The rule skips a call inside a `static`, and a call inside a closure
/// that one of these functions takes:
///
/// - `std::sync::LazyLock::new`
/// - `std::sync::OnceLock::get_or_init` and `get_or_try_init`
/// - `once_cell::sync::Lazy::new`
/// - `once_cell::sync::OnceCell::get_or_init` and `get_or_try_init`
///
/// It also skips a call in a constructor: a function of an `impl` whose
/// return type mentions `Self` or the type of the `impl`. A constructor may
/// run once per program, and only its author knows.
///
/// A function counts when the `Resolution` decoration of its called name
/// identifies its definition. Rust-analyzer resolves it, so a `use` and a
/// rename reach the definition. A local function with the same name
/// resolves to itself instead. A call of `Regex::new` without the
/// decoration keeps the rule silent. A closure whose function has no
/// decoration is not an initializer, because a skip needs proof.
///
/// The rule checks test code too, because a test can compile its pattern
/// once as well. Code inside a macro argument or a macro body is invisible
/// to the rule. Tree-sitter does not parse it as code, and the provider
/// resolves no name in it.
///
/// # Examples
///
/// ```text
/// // DON'T
/// fn is_number(s: &str) -> bool {
///     Regex::new(r"^\d+$").unwrap().is_match(s)
/// }
///
/// // DO
/// static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+$").unwrap());
///
/// fn is_number(s: &str) -> bool {
///     NUMBER.is_match(s)
/// }
/// ```
///
/// The rule reads what each called name resolves to, which the Rust
/// provider attaches as decorations. This example attaches it by hand.
///
/// ```
/// use regex_per_call::RegexPerCall;
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, Resolution, TypePath};
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
///
/// let mut tree = parse("fn f() { regex::Regex::new(\"a+\"); }", Language::Rust);
/// let function = tree.root_node().named_child(0).unwrap();
/// let statement = function.child_by_field_name("body").unwrap().named_child(0).unwrap();
/// let call = statement.named_child(0).unwrap();
/// let name = call.child_by_field_name("function").unwrap().id();
/// let new = Resolution::builder()
///     .kind(DefinitionKind::AssociatedFunction)
///     .origin(DefinitionOrigin::OtherCrate)
///     .krate("regex")
///     .path(TypePath::builder().krate("regex").modules(["regex", "string", "Regex"]).name("new").build())
///     .build();
/// tree.decorations_mut().insert(name, new);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(RegexPerCall));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct RegexPerCall;

impl RustLintPass for RegexPerCall {
    fn check_call_expression(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let Some(compiler) = called_path(node)
            .and_then(|path| COMPILERS.iter().find(|known| *path == known.definition))
        else {
            return Vec::new();
        };
        if !has_literal_pattern(node) || runs_once(node) || in_constructor(node) {
            return Vec::new();
        }

        vec![
            Diagnostic::builder()
                .rule_id(RULE_ID)
                .severity(Severity::Error)
                .message(format!(
                    "compile a literal pattern once, in a `static` that holds a `LazyLock`: move this {} into its initializer",
                    compiler.call
                ))
                .span(node.span())
                .build(),
        ]
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for RegexPerCall {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<Resolution>()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [RegexPerCall]];

/// A function that compiles a pattern
struct Compiler {
    /// The path of the definition, which `Resolution` gives
    ///
    /// A crate that moves the definition to another module needs a new
    /// entry, or the rule misses the calls of its new version.
    definition: TypePathRef<'static>,
    /// The code that moves into the initializer, as the message calls it
    call: &'static str,
}

/// Every function that the rule reports
const COMPILERS: [Compiler; 4] = [
    Compiler {
        definition: TypePathRef::builder()
            .krate("regex")
            .modules(&["regex", "string", "Regex"])
            .name("new")
            .build(),
        call: "call of `regex::Regex::new`",
    },
    Compiler {
        definition: TypePathRef::builder()
            .krate("regex")
            .modules(&["regex", "bytes", "Regex"])
            .name("new")
            .build(),
        call: "call of `regex::bytes::Regex::new`",
    },
    Compiler {
        definition: TypePathRef::builder()
            .krate("regex")
            .modules(&["builders", "string", "RegexBuilder"])
            .name("new")
            .build(),
        call: "`regex::RegexBuilder::new` chain up to its `.build()`",
    },
    Compiler {
        definition: TypePathRef::builder()
            .krate("regex")
            .modules(&["builders", "bytes", "RegexBuilder"])
            .name("new")
            .build(),
        call: "`regex::bytes::RegexBuilder::new` chain up to its `.build()`",
    },
];

/// Every function whose closure argument runs once
///
/// A crate that moves the definition to another module needs a new entry.
/// Otherwise the rule reports the calls in the initializers of its new
/// version.
const INITIALIZERS: [TypePathRef<'static>; 6] = [
    TypePathRef::builder()
        .krate("std")
        .modules(&["sync", "lazy_lock", "LazyLock"])
        .name("new")
        .build(),
    TypePathRef::builder()
        .krate("std")
        .modules(&["sync", "once_lock", "OnceLock"])
        .name("get_or_init")
        .build(),
    TypePathRef::builder()
        .krate("std")
        .modules(&["sync", "once_lock", "OnceLock"])
        .name("get_or_try_init")
        .build(),
    TypePathRef::builder()
        .krate("once_cell")
        .modules(&["sync", "Lazy"])
        .name("new")
        .build(),
    TypePathRef::builder()
        .krate("once_cell")
        .modules(&["sync", "OnceCell"])
        .name("get_or_init")
        .build(),
    TypePathRef::builder()
        .krate("once_cell")
        .modules(&["sync", "OnceCell"])
        .name("get_or_try_init")
        .build(),
];

/// The kinds of node that hold a string literal
const STRING_LITERALS: [&str; 2] = ["string_literal", "raw_string_literal"];

/// Returns the path of the definition that `call` calls, which `Resolution` gives
///
/// The called name of a method call is the method, as `get_or_init` in
/// `CELL.get_or_init(..)`.
fn called_path<'a>(call: &DecoratedNode<'a>) -> Option<&'a TypePath> {
    let function = call.child_by_field_name("function")?;
    let name = match function.kind() {
        "field_expression" => function.child_by_field_name("field")?,
        _ => function,
    };

    name.decoration::<Resolution>()?.path()
}

/// Returns whether the first argument of `call` is a string literal
fn has_literal_pattern(call: &DecoratedNode<'_>) -> bool {
    call.child_by_field_name("arguments")
        .and_then(|arguments| arguments.named_child(0))
        .is_some_and(|pattern| STRING_LITERALS.contains(&pattern.kind()))
}

/// Returns whether `call` sits in a `static` or in a closure that an initializer runs once
fn runs_once(call: &DecoratedNode<'_>) -> bool {
    successors(call.parent(), DecoratedNode::parent)
        .any(|ancestor| ancestor.kind() == "static_item" || is_initializer(&ancestor))
}

/// Returns whether `node` is a closure that a call of an initializer takes
fn is_initializer(node: &DecoratedNode<'_>) -> bool {
    node.kind() == "closure_expression"
        && node
            .parent()
            .and_then(|arguments| arguments.parent())
            .and_then(|call| called_path(&call))
            .is_some_and(|path| INITIALIZERS.iter().any(|known| *path == *known))
}

/// Returns whether `call` sits in a constructor
///
/// A constructor is a function of an `impl` whose return type mentions
/// `Self` or the type of the `impl`, such as `Result<Self, Error>`.
fn in_constructor(call: &DecoratedNode<'_>) -> bool {
    let Some(function) = successors(call.parent(), DecoratedNode::parent)
        .find(|node| node.kind() == "function_item")
    else {
        return false;
    };
    let Some(owner) = function
        .parent()
        .and_then(|list| list.parent())
        .filter(|item| item.kind() == "impl_item")
        .and_then(|item| item.child_by_field_name("type"))
    else {
        return false;
    };
    let Some(returned) = function.child_by_field_name("return_type") else {
        return false;
    };
    let returned = type_names(&returned);
    let owner = type_names(&owner).first().copied();

    returned
        .iter()
        .any(|name| *name == "Self" || Some(*name) == owner)
}

/// Returns the name of each type that `node` spells, in the order of the source
fn type_names<'a>(node: &DecoratedNode<'a>) -> Vec<&'a str> {
    if node.kind() == "type_identifier" {
        return vec![node.text()];
    }
    node.named_children()
        .iter()
        .flat_map(|child| type_names(child))
        .collect()
}

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin};
    use stiles_testing::{assert_diagnostic, execute, parse_at};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// The path the tests give a file the rule checks
    const LIBRARY: &str = "/work/project/crates/parser/src/number.rs";

    /// Returns what the provider attaches to a name of the function that `path` spells
    ///
    /// The path spells the crate, the modules, and the name of the
    /// definition, as `regex::regex::string::Regex::new`. The crate
    /// `sample` is the checked one.
    fn function(path: &str) -> Resolution {
        let segments: Vec<&str> = path.split("::").collect();
        let [krate, modules @ .., name] = segments.as_slice() else {
            panic!("the path `{path}` should hold a crate and an item");
        };
        let origin = match *krate {
            "sample" => DefinitionOrigin::SameCrate,
            _ => DefinitionOrigin::OtherCrate,
        };
        Resolution::builder()
            .kind(DefinitionKind::AssociatedFunction)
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

    /// Returns the names that every test resolves, each to its definition
    fn standard_names() -> Vec<(&'static str, Resolution)> {
        vec![
            ("Regex::new", function("regex::regex::string::Regex::new")),
            (
                "regex::Regex::new",
                function("regex::regex::string::Regex::new"),
            ),
            (
                "regex::bytes::Regex::new",
                function("regex::regex::bytes::Regex::new"),
            ),
            (
                "RegexBuilder::new",
                function("regex::builders::string::RegexBuilder::new"),
            ),
            (
                "regex::bytes::RegexBuilder::new",
                function("regex::builders::bytes::RegexBuilder::new"),
            ),
            (
                "LazyLock::new",
                function("std::sync::lazy_lock::LazyLock::new"),
            ),
            (
                "get_or_init",
                function("std::sync::once_lock::OnceLock::get_or_init"),
            ),
            ("Lazy::new", function("once_cell::sync::Lazy::new")),
        ]
    }

    /// Attaches each resolution to every name in `tree` that `names` spells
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

    /// Collects the id and the resolution of each name below `node` that `names` spells
    fn collect_names(
        node: &DecoratedNode<'_>,
        names: &[(&str, Resolution)],
        found: &mut Vec<(usize, Resolution)>,
    ) {
        if node.kind() == "token_tree" {
            return;
        }
        if ["identifier", "scoped_identifier", "field_identifier"].contains(&node.kind())
            && let Some((_, resolution)) = names
                .iter()
                .rev()
                .find(|(spelling, _)| *spelling == node.text())
        {
            found.push((node.id(), resolution.clone()));
        }
        for child in node.named_children() {
            collect_names(&child, names, found);
        }
    }

    /// Returns the diagnostics the rule reports for `source`, with `names`
    /// resolved on top of the standard names
    ///
    /// A spelling in `names` replaces the standard resolution of that spelling.
    fn diagnostics_resolving(source: &str, names: &[(&str, Resolution)]) -> Vec<Diagnostic> {
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        let mut all = standard_names();
        all.extend(names.iter().cloned());
        resolve(&mut tree, &all);
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(RegexPerCall))];
        execute(&tree, &mut passes)
    }

    /// Returns the messages the rule reports for `source`, with `names`
    /// resolved on top of the standard names
    fn messages_resolving(source: &str, names: &[(&str, Resolution)]) -> Vec<String> {
        diagnostics_resolving(source, names)
            .iter()
            .map(|diagnostic| diagnostic.message().to_owned())
            .collect()
    }

    /// Returns the messages the rule reports for `source`, which resolves
    /// only the standard names
    fn messages(source: &str) -> Vec<String> {
        messages_resolving(source, &[])
    }

    /// The finding text for a call of `regex::Regex::new`
    const REGEX_MESSAGE: &str = "compile a literal pattern once, in a `static` that holds a `LazyLock`: move this call of `regex::Regex::new` into its initializer";

    /// The finding text for a call of `regex::bytes::Regex::new`
    const BYTES_REGEX_MESSAGE: &str = "compile a literal pattern once, in a `static` that holds a `LazyLock`: move this call of `regex::bytes::Regex::new` into its initializer";

    /// The finding text for a call of `regex::RegexBuilder::new`
    const BUILDER_MESSAGE: &str = "compile a literal pattern once, in a `static` that holds a `LazyLock`: move this `regex::RegexBuilder::new` chain up to its `.build()` into its initializer";

    /// The finding text for a call of `regex::bytes::RegexBuilder::new`
    const BYTES_BUILDER_MESSAGE: &str = "compile a literal pattern once, in a `static` that holds a `LazyLock`: move this `regex::bytes::RegexBuilder::new` chain up to its `.build()` into its initializer";

    #[test]
    fn bytes_regex_builder_is_flagged() {
        let messages = messages(
            "fn f() { let re = regex::bytes::RegexBuilder::new(\"a+\").unicode(false).build(); }",
        );

        assert_eq!(messages, vec![BYTES_BUILDER_MESSAGE]);
    }

    #[test]
    fn bytes_regex_is_flagged() {
        let messages = messages("fn f() { let re = regex::bytes::Regex::new(\"a+\"); }");

        assert_eq!(messages, vec![BYTES_REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_closure_of_a_const_is_flagged() {
        let source = "const NUMBER: fn() -> Regex = || Regex::new(\"a+\").unwrap();";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_closure_of_another_function_is_flagged() {
        let source = "fn f(lines: &[&str]) {\n    let found: Vec<_> = lines.iter().map(|line| Regex::new(\"a+\")).collect();\n}";

        let messages =
            messages_resolving(source, &[("map", function("core::iter::Iterator::map"))]);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_closure_without_a_resolution_is_flagged() {
        let source = "fn f(cell: &Cell) {\n    cell.fill(|| Regex::new(\"a+\"));\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_function_inside_a_typed_block_is_flagged() {
        let source = "fn f() {\n    let parser: Parser = {\n        fn make() -> Parser {\n            Parser::from(Regex::new(\"a+\"))\n        }\n        make()\n    };\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_function_of_a_trait_returning_self_is_flagged() {
        let source = "trait Parse {\n    fn parse() -> Self {\n        Self::from(Regex::new(\"a+\"))\n    }\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_function_of_an_impl_is_flagged() {
        let source = "impl Parser {\n    fn is_number(&self, s: &str) -> bool {\n        Regex::new(\"a+\").unwrap().is_match(s)\n    }\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_function_returning_a_type_argument_of_the_impl_is_flagged() {
        let source = "impl Parser<Token> {\n    fn token() -> Token {\n        Token::from(Regex::new(\"a+\"))\n    }\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_function_returning_another_type_of_an_impl_is_flagged() {
        let source = "impl Parser {\n    fn pattern() -> Regex {\n        Regex::new(\"a+\").unwrap()\n    }\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_function_without_a_return_type_of_an_impl_is_flagged() {
        let source =
            "impl Parser {\n    fn check() {\n        Regex::new(\"a+\").unwrap();\n    }\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_get_or_init_of_another_type_is_flagged() {
        let source = "fn f(cache: &Cache) {\n    cache.get_or_init(|| Regex::new(\"a+\"));\n}";

        let messages = messages_resolving(
            source,
            &[("get_or_init", function("sample::Cache::get_or_init"))],
        );

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_a_lazy_lock_initializer_inside_a_function_is_not_flagged() {
        let source = "fn f() {\n    let number = LazyLock::new(|| Regex::new(\"a+\").unwrap());\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_once_cell_get_or_init_is_not_flagged() {
        let source = "static NUMBER: OnceCell<Regex> = OnceCell::new();\nfn number() -> &'static Regex {\n    NUMBER.get_or_init(|| Regex::new(\"a+\").unwrap())\n}";

        let messages = messages_resolving(
            source,
            &[(
                "get_or_init",
                function("once_cell::sync::OnceCell::get_or_init"),
            )],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_once_cell_get_or_try_init_is_not_flagged() {
        let source = "static NUMBER: OnceCell<Regex> = OnceCell::new();\nfn number() -> Result<&'static Regex, Error> {\n    NUMBER.get_or_try_init(|| Regex::new(\"a+\"))\n}";

        let messages = messages_resolving(
            source,
            &[(
                "get_or_try_init",
                function("once_cell::sync::OnceCell::get_or_try_init"),
            )],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_once_cell_lazy_outside_a_static_is_not_flagged() {
        let source = "fn f() {\n    let number = Lazy::new(|| Regex::new(\"a+\").unwrap());\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_once_lock_get_or_try_init_is_not_flagged() {
        let source = "static NUMBER: OnceLock<Regex> = OnceLock::new();\nfn number() -> Result<&'static Regex, Error> {\n    NUMBER.get_or_try_init(|| Regex::new(\"a+\"))\n}";

        let messages = messages_resolving(
            source,
            &[(
                "get_or_try_init",
                function("std::sync::once_lock::OnceLock::get_or_try_init"),
            )],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_once_lock_initializer_is_not_flagged() {
        let source = "static NUMBER: OnceLock<Regex> = OnceLock::new();\nfn number() -> &'static Regex {\n    NUMBER.get_or_init(|| Regex::new(\"a+\").unwrap())\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_static_once_cell_lazy_is_not_flagged() {
        let source = "static NUMBER: Lazy<Regex> = Lazy::new(|| Regex::new(r\"^\\d+$\").unwrap());";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_static_without_a_resolved_initializer_is_not_flagged() {
        let source = "static NUMBER: Cached<Regex> = Cached::new(|| Regex::new(\"a+\").unwrap());";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_test_function_is_flagged() {
        let source = "#[test]\nfn parses() {\n    let re = Regex::new(\"a+\").unwrap();\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_in_an_argument_of_an_initializer_that_is_not_a_closure_is_flagged() {
        let source = "fn f() {\n    let number = LazyLock::new(compile(Regex::new(\"a+\")));\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_inside_a_macro_is_not_flagged() {
        let messages = messages("fn f() { check!(Regex::new(\"a+\")); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_of_a_local_function_with_the_same_name_is_not_flagged() {
        let source = "fn f() { let re = Regex::new(\"a+\"); }";

        let messages =
            messages_resolving(source, &[("Regex::new", function("sample::Regex::new"))]);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_with_a_constant_pattern_is_not_flagged() {
        let messages = messages("fn f() { let re = Regex::new(PATTERN); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_with_a_pattern_from_format_is_not_flagged() {
        let source = "fn f(word: &str) -> bool {\n    Regex::new(&format!(\"^{word}$\")).unwrap().is_match(word)\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_with_a_raw_string_pattern_is_flagged() {
        let messages = messages("fn f() { let re = Regex::new(r\"^\\d+$\"); }");

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn call_without_a_resolution_is_not_flagged() {
        let tree = parse_at(
            LIBRARY,
            "fn f() { let re = regex::Regex::new(\"a+\"); }",
            Language::Rust,
        );
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(RegexPerCall))];

        let diagnostics = execute(&tree, &mut passes);

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn call_without_arguments_is_not_flagged() {
        let messages = messages("fn f() { let re = Regex::new(); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn constructor_of_a_generic_type_is_not_flagged() {
        let source = "impl<T> Parser<T> {\n    fn new() -> Parser<T> {\n        Parser { number: Regex::new(\"a+\").unwrap(), marker: PhantomData }\n    }\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn constructor_returning_a_result_of_self_is_not_flagged() {
        let source = "impl Parser {\n    fn new() -> Result<Self, Error> {\n        let number = Regex::new(\"a+\")?;\n        Ok(Self { number })\n    }\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn constructor_returning_self_is_not_flagged() {
        let source = "impl Parser {\n    fn new() -> Self {\n        Self { number: Regex::new(\"a+\").unwrap() }\n    }\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn constructor_returning_the_type_of_the_impl_is_not_flagged() {
        let source = "impl Parser {\n    fn new() -> Parser {\n        Parser { number: Regex::new(\"a+\").unwrap() }\n    }\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn diagnostic_has_rule_id_severity_and_span() {
        let diagnostics = diagnostics_resolving("fn f() { let re = Regex::new(\"a+\"); }", &[]);

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.regex-per-call")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 18..34);
    }

    #[test]
    fn diagnostic_is_reported_once_per_call() {
        let source =
            "fn f() {\n    let a = Regex::new(\"a+\");\n    let b = Regex::new(\"b+\");\n}";

        let diagnostics = diagnostics_resolving(source, &[]);

        assert_eq!(diagnostics.len(), 2);
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        let mut tree = stiles_testing::parse(source, Language::Rust);
        resolve(&mut tree, &standard_names());
        execute(
            &tree,
            &mut [Box::new(RustLintPassAdapter::new(RegexPerCall))],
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
    fn reads_returns_the_resolution() {
        let reads = stiles_plugin::DeclaresRules::reads(&RegexPerCall);

        assert_eq!(reads, stiles_plugin::Reads::of::<Resolution>());
    }

    #[test]
    fn regex_after_a_renaming_use_is_flagged() {
        let source = "use regex::Regex as Pattern;\nfn f() { let re = Pattern::new(\"a+\"); }";

        let messages = messages_resolving(
            source,
            &[("Pattern::new", function("regex::regex::string::Regex::new"))],
        );

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn regex_builder_is_flagged() {
        let messages = messages(
            "fn f() { let re = RegexBuilder::new(\"a+\").case_insensitive(true).build(); }",
        );

        assert_eq!(messages, vec![BUILDER_MESSAGE]);
    }

    #[test]
    fn regex_with_a_full_path_is_flagged() {
        let messages = messages("fn f() { let re = regex::Regex::new(\"a+\"); }");

        assert_eq!(messages, vec![REGEX_MESSAGE]);
    }

    #[test]
    fn static_inside_a_function_is_not_flagged() {
        let source = "fn is_number(s: &str) -> bool {\n    static NUMBER: Cached<Regex> = Cached::new(|| Regex::new(\"a+\").unwrap());\n    NUMBER.is_match(s)\n}";

        let messages = messages(source);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<RegexPerCall>();
    }

    #[test]
    fn trait_send_compiler() {
        fn assert_send<T: Send>() {}
        assert_send::<Compiler>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<RegexPerCall>();
    }

    #[test]
    fn trait_sync_compiler() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<Compiler>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<RegexPerCall>();
    }

    #[test]
    fn trait_unpin_compiler() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<Compiler>();
    }
}
