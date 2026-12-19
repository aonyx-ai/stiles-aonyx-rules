use stiles_rust::decorations::{Resolution, TypePathRef};
use stiles_rust::{RuleId, RustLintPass};
use stiles_types::{DecoratedNode, Diagnostic, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(discarded_error::RULE_ID.as_str(), "lint.discarded-error");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.discarded-error");

/// The type whose inherent methods the rule looks for
const RESULT: TypePathRef<'static> = TypePathRef::builder()
    .krate("core")
    .modules(&["result"])
    .name("Result")
    .build();

/// The methods of `Option` that put a value in place of a `None`
const OPTION_DEFAULTS: [&str; 3] = ["unwrap_or", "unwrap_or_default", "unwrap_or_else"];

/// The fix that every finding asks for
const ADVICE: &str = "propagate the error with `?`, and apply a default only to an `Option` that the specification defines";

/// Flags a `Result` whose error a default value or `filter_map` discards
///
/// `.unwrap_or_default()` on a `Result` turns every error into a plausible
/// value. A broken configuration file then looks like an empty one, and
/// nobody learns why. The error should reach a caller that can report it,
/// so the rule asks for `?` in its place.
///
/// The rule reports four forms on a `Result`:
///
/// - `.unwrap_or_default()` and `.unwrap_or(..)`
/// - `.unwrap_or_else(|_| ..)`, whose closure ignores the error
/// - `.ok()` with an `.unwrap_or(..)`, an `.unwrap_or_default()`, or an
///   `.unwrap_or_else(..)` after it
/// - `filter_map(Result::ok)`, and `filter_map` with a closure whose body is
///   `.ok()` on a `Result`, as `|line| line.parse().ok()`
///
/// A default on an `Option` stays, because that is how code writes a
/// default that the specification defines, such as for an optional header.
/// The default then comes after the error was propagated, as in
/// `find_limit(&config)?.unwrap_or(DEFAULT_LIMIT)`. A closure that binds
/// its argument to a name can read the error and handle it, so the rule
/// leaves `.unwrap_or_else(|error| ..)` alone. The rule does not look at a
/// `match` arm such as `Err(_) => Vec::new()`.
///
/// A method counts when its `Resolution` decoration identifies an inherent
/// method of `core::result::Result`. Rust-analyzer resolves the method from
/// the type of its receiver, so the decoration proves that the receiver is
/// a `Result`. A method of a trait that a project implements for `Result`
/// resolves to the trait instead. A method without the decoration keeps
/// the rule silent. Code inside a macro argument or a macro body is
/// invisible to the rule. Tree-sitter does not parse it as code, and the
/// provider resolves no name in it.
///
/// # Examples
///
/// ```text
/// // DON'T
/// fn setup(path: &Path, lines: &[&str]) -> Result<Setup, Error> {
///     let config = load_config(path).unwrap_or_default();
///     let items: Vec<Item> = lines.iter().filter_map(|l| l.parse().ok()).collect();
///     Ok(Setup { config, items })
/// }
///
/// // DO
/// fn setup(path: &Path, lines: &[&str]) -> Result<Setup, Error> {
///     let config = load_config(path)?;
///     let items: Vec<Item> = lines.iter().map(|l| l.parse()).collect::<Result<_, _>>()?;
///     Ok(Setup { config, items })
/// }
/// ```
///
/// The rule reads what each method resolves to, which the Rust provider
/// attaches as decorations. This example attaches it by hand.
///
/// ```
/// use discarded_error::DiscardedError;
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, Resolution, TypePath};
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
///
/// let mut tree = parse("fn f() { load().unwrap_or_default(); }", Language::Rust);
/// let function = tree.root_node().named_child(0).unwrap();
/// let statement = function.child_by_field_name("body").unwrap().named_child(0).unwrap();
/// let call = statement.named_child(0).unwrap();
/// let method = call.child_by_field_name("function").unwrap();
/// let name = method.child_by_field_name("field").unwrap().id();
/// let unwrap_or_default = Resolution::builder()
///     .kind(DefinitionKind::Method)
///     .origin(DefinitionOrigin::OtherCrate)
///     .krate("core")
///     .path(
///         TypePath::builder()
///             .krate("core")
///             .modules(["result", "Result"])
///             .name("unwrap_or_default")
///             .build(),
///     )
///     .parent(TypePath::builder().krate("core").modules(["result"]).name("Result").build())
///     .build();
/// tree.decorations_mut().insert(name, unwrap_or_default);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(DiscardedError));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct DiscardedError;

impl RustLintPass for DiscardedError {
    fn check_call_expression(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let Some(message) = MethodCall::of(node).and_then(|call| finding(&call)) else {
            return Vec::new();
        };

        vec![
            Diagnostic::builder()
                .rule_id(RULE_ID)
                .severity(Severity::Error)
                .message(message)
                .span(node.span())
                .build(),
        ]
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for DiscardedError {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<Resolution>()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [DiscardedError]];

/// A call of a method on a receiver, as `receiver.name(arguments)`
struct MethodCall<'a> {
    receiver: DecoratedNode<'a>,
    name: DecoratedNode<'a>,
    arguments: DecoratedNode<'a>,
}

impl<'a> MethodCall<'a> {
    /// Returns the method call that `call` makes, if it calls a method
    ///
    /// Tree-sitter parses `value.name()` as a call of a field expression,
    /// and `value.name::<T>()` as a call of a generic function around it.
    /// Only a field expression has a value and a field, so a call of any
    /// other callee gives [`None`].
    fn of(call: &DecoratedNode<'a>) -> Option<Self> {
        let function = call.child_by_field_name("function")?;
        let access = match function.kind() {
            "generic_function" => function.child_by_field_name("function")?,
            _ => function,
        };

        Some(Self {
            receiver: access.child_by_field_name("value")?,
            name: access.child_by_field_name("field")?,
            arguments: call.child_by_field_name("arguments")?,
        })
    }

    /// Returns the only argument of the call, or [`None`] for any other count
    fn only_argument(&self) -> Option<DecoratedNode<'a>> {
        let arguments: Vec<DecoratedNode<'a>> = self
            .arguments
            .named_children()
            .into_iter()
            .filter(|argument| !is_comment(argument))
            .collect();
        let [argument] = arguments.as_slice() else {
            return None;
        };

        Some(*argument)
    }
}

/// Returns the message for a call that discards the error of a `Result`
fn finding(call: &MethodCall<'_>) -> Option<String> {
    let discards = match result_method(&call.name) {
        Some("unwrap_or_default") => "`.unwrap_or_default()`",
        Some("unwrap_or") => "`.unwrap_or(..)`",
        Some("unwrap_or_else") if call.only_argument().is_some_and(|f| ignores_its_input(&f)) => {
            "`.unwrap_or_else(|_| ..)`"
        }
        Some(_) | None => return defaulted_ok(call).or_else(|| filter_map_ok(call)),
    };

    Some(format!(
        "{discards} on a `Result` discards its error; {ADVICE}"
    ))
}

/// Returns the message for a default that follows `.ok()` on a `Result`
///
/// `.ok()` returns an `Option`, so a method of that name after it is the
/// method of `Option`, whose inherent methods take precedence over a trait.
fn defaulted_ok(call: &MethodCall<'_>) -> Option<String> {
    let name = call.name.text();
    if !OPTION_DEFAULTS.contains(&name) {
        return None;
    }
    let inner = MethodCall::of(&call.receiver)?;
    if result_method(&inner.name) != Some("ok") {
        return None;
    }

    let arguments = match name {
        "unwrap_or_default" => "()",
        _ => "(..)",
    };

    Some(format!(
        "`.ok().{name}{arguments}` discards the error of a `Result`; {ADVICE}"
    ))
}

/// Returns the message for a `filter_map` that keeps only the `Ok` values
fn filter_map_ok(call: &MethodCall<'_>) -> Option<String> {
    if call.name.text() != "filter_map" {
        return None;
    }
    let argument = call.only_argument()?;
    let keeps_ok = match argument.kind() {
        "closure_expression" => argument
            .child_by_field_name("body")
            .and_then(|body| MethodCall::of(&body))
            .is_some_and(|body| result_method(&body.name) == Some("ok")),
        _ => result_method(&argument) == Some("ok"),
    };
    if !keeps_ok {
        return None;
    }

    Some(format!(
        "`filter_map` with `Result::ok` discards the error of each `Result`; collect the items into a `Result`, then {ADVICE}"
    ))
}

/// Returns the name of the method of `Result` that `name` resolves to
///
/// The provider resolves the name of a called method, and a path such as
/// `Result::ok`. An inherent method of `Result` has `Result` as its parent.
/// A name without a [`Resolution`] refers to no method of `Result`.
fn result_method<'a>(name: &DecoratedNode<'a>) -> Option<&'a str> {
    let resolution = name.decoration::<Resolution>()?;
    if resolution.parent().is_none_or(|parent| parent != &RESULT) {
        return None;
    }

    resolution.path().map(|path| path.name())
}

/// Returns whether `closure` takes one argument that its pattern ignores
///
/// Only a closure has parameters, so any other argument gives `false`.
/// Tree-sitter parses the `_` of `|_|` as a token, and the `_` of
/// `|_: Error|` as the pattern of a parameter. Any name binds the argument,
/// and the body can read it, also inside a macro, where the rule cannot see.
fn ignores_its_input(closure: &DecoratedNode<'_>) -> bool {
    let Some(parameters) = closure.child_by_field_name("parameters") else {
        return false;
    };
    let inputs: Vec<DecoratedNode<'_>> = (0..)
        .map_while(|index| parameters.child(index))
        .filter(|child| !["|", ","].contains(&child.kind()) && !is_comment(child))
        .collect();
    let [input] = inputs.as_slice() else {
        return false;
    };

    let pattern = match input.kind() {
        "parameter" => input.child_by_field_name("pattern"),
        _ => Some(*input),
    };
    pattern.is_some_and(|pattern| pattern.kind() == "_")
}

/// Returns whether `node` is a comment, which the rule skips between arguments
fn is_comment(node: &DecoratedNode<'_>) -> bool {
    ["line_comment", "block_comment"].contains(&node.kind())
}

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, TypePath};
    use stiles_testing::{assert_diagnostic, execute, parse, parse_at};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// The path the tests give a file the rule checks
    const LIBRARY: &str = "/work/project/crates/setup/src/config.rs";

    /// Returns what the provider attaches to the name of the method that `path` spells
    ///
    /// The path spells the crate, the modules, the type or the trait, and
    /// the method, as `core::result::Result::ok`. The type or the trait is
    /// the parent of the method.
    fn method(path: &str) -> Resolution {
        let segments: Vec<&str> = path.split("::").collect();
        let [krate, modules @ .., owner, name] = segments.as_slice() else {
            panic!("the path `{path}` should give a crate, an owner, and a method");
        };
        let origin = match *krate {
            "sample" => DefinitionOrigin::SameCrate,
            _ => DefinitionOrigin::OtherCrate,
        };
        Resolution::builder()
            .kind(DefinitionKind::Method)
            .origin(origin)
            .krate(krate)
            .path(
                TypePath::builder()
                    .krate(krate)
                    .modules(modules.iter().chain([owner]).copied())
                    .name(name)
                    .build(),
            )
            .parent(
                TypePath::builder()
                    .krate(krate)
                    .modules(modules.iter().copied())
                    .name(owner)
                    .build(),
            )
            .build()
    }

    /// Returns what the provider attaches to the name of the method `name` of `Result`
    fn result_method(name: &str) -> Resolution {
        method(&format!("core::result::Result::{name}"))
    }

    /// Returns what the provider attaches to the name of the method `name` of `Option`
    fn option_method(name: &str) -> Resolution {
        method(&format!("core::option::Option::{name}"))
    }

    /// Attaches each resolution to every name in `tree` that `names` spells
    ///
    /// A spelling of a method call, as `config.unwrap_or_default`, resolves
    /// the name of the method. A spelling of a path, as `Result::ok`,
    /// resolves the path.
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
        let name = match node.kind() {
            "field_expression" => node.child_by_field_name("field"),
            "scoped_identifier" => Some(*node),
            _ => None,
        };
        if let Some(name) = name
            && let Some((_, resolution)) =
                names.iter().find(|(spelling, _)| *spelling == node.text())
        {
            found.push((name.id(), resolution.clone()));
        }
        for child in node.named_children() {
            collect_names(&child, names, found);
        }
    }

    /// Returns the diagnostics the rule reports for `tree`
    fn run(tree: &DecoratedTree) -> Vec<Diagnostic> {
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(DiscardedError))];
        execute(tree, &mut passes)
    }

    /// Returns the messages the rule reports for `source`, with `names` resolved
    fn messages(source: &str, names: &[(&str, Resolution)]) -> Vec<String> {
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        resolve(&mut tree, names);
        run(&tree)
            .iter()
            .map(|diagnostic| diagnostic.message().to_owned())
            .collect()
    }

    /// Returns the finding text for a default on a `Result`
    fn default_message(form: &str) -> String {
        format!("{form} on a `Result` discards its error; {ADVICE}")
    }

    /// Returns the finding text for a default after `.ok()`, as `.unwrap_or(..)`
    fn ok_message(form: &str) -> String {
        format!("`.ok(){form}` discards the error of a `Result`; {ADVICE}")
    }

    /// Returns the finding text for a `filter_map` over `Result::ok`
    fn filter_map_message() -> String {
        format!(
            "`filter_map` with `Result::ok` discards the error of each `Result`; collect the items into a `Result`, then {ADVICE}"
        )
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        let mut tree = parse(source, Language::Rust);
        resolve(
            &mut tree,
            &[
                (
                    "load_config(path).unwrap_or_default",
                    result_method("unwrap_or_default"),
                ),
                ("l.parse().ok", result_method("ok")),
            ],
        );
        run(&tree)
    }

    #[test]
    fn diagnostic_has_rule_id_severity_and_span() {
        let source = "fn f() { load().unwrap_or_default(); }";
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        resolve(
            &mut tree,
            &[(
                "load().unwrap_or_default",
                result_method("unwrap_or_default"),
            )],
        );

        let diagnostics = run(&tree);

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.discarded-error")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 9..35);
    }

    #[test]
    fn diagnostic_is_reported_once() {
        let source = "fn f() { load().unwrap_or_default(); }";
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        resolve(
            &mut tree,
            &[(
                "load().unwrap_or_default",
                result_method("unwrap_or_default"),
            )],
        );

        let diagnostics = run(&tree);

        assert_eq!(diagnostics.len(), 1);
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

    #[test]
    fn filter_map_over_a_closure_of_another_ok_is_not_flagged() {
        let source = "fn f(replies: Vec<Reply>) { replies.iter().filter_map(|r| r.ok()); }";

        let messages = messages(source, &[("r.ok", method("sample::Reply::ok"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn filter_map_over_a_closure_of_ok_without_resolution_is_not_flagged() {
        let source = "fn f(lines: &[&str]) { lines.iter().filter_map(|l| l.parse().ok()); }";

        let messages = messages(source, &[]);

        assert!(messages.is_empty());
    }

    #[test]
    fn filter_map_over_a_closure_of_result_err_is_not_flagged() {
        let source = "fn f(items: Vec<R>) { items.iter().filter_map(|r| r.err()); }";

        let messages = messages(source, &[("r.err", result_method("err"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn filter_map_over_a_closure_of_result_ok_is_flagged() {
        let source = "fn f(lines: &[&str]) { lines.iter().filter_map(|l| l.parse().ok()); }";

        let messages = messages(source, &[("l.parse().ok", result_method("ok"))]);

        assert_eq!(messages, vec![filter_map_message()]);
    }

    #[test]
    fn filter_map_over_a_closure_that_ends_in_another_call_is_not_flagged() {
        let source = "fn f(items: Vec<Item>) { items.iter().filter_map(|i| i.ok().map(g)); }";

        let messages = messages(source, &[("i.ok", result_method("ok"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn filter_map_over_another_function_is_not_flagged() {
        let source = "fn f(items: Vec<Item>) { items.into_iter().filter_map(Item::ok); }";

        let messages = messages(source, &[("Item::ok", method("sample::Item::ok"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn filter_map_over_result_err_is_not_flagged() {
        let source = "fn f(items: Vec<R>) { items.into_iter().filter_map(Result::err); }";

        let messages = messages(source, &[("Result::err", result_method("err"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn filter_map_over_result_ok_after_a_comment_is_flagged() {
        let source = "fn f(items: Vec<R>) { items.into_iter().filter_map(/* ok */ Result::ok); }";

        let messages = messages(source, &[("Result::ok", result_method("ok"))]);

        assert_eq!(messages, vec![filter_map_message()]);
    }

    #[test]
    fn filter_map_over_result_ok_is_flagged() {
        let source = "fn f(items: Vec<R>) { items.into_iter().filter_map(Result::ok); }";

        let messages = messages(source, &[("Result::ok", result_method("ok"))]);

        assert_eq!(messages, vec![filter_map_message()]);
    }

    #[test]
    fn filter_map_over_result_ok_with_turbofish_is_flagged() {
        let source = "fn f(items: Vec<R>) { items.into_iter().filter_map::<u8, _>(Result::ok); }";

        let messages = messages(source, &[("Result::ok", result_method("ok"))]);

        assert_eq!(messages, vec![filter_map_message()]);
    }

    #[test]
    fn filter_map_over_result_ok_without_resolution_is_not_flagged() {
        let source = "fn f(items: Vec<R>) { items.into_iter().filter_map(Result::ok); }";

        let messages = messages(source, &[]);

        assert!(messages.is_empty());
    }

    #[test]
    fn filter_map_with_two_arguments_is_not_flagged() {
        let source = "fn f(items: Items) { items.filter_map(Result::ok, 1); }";

        let messages = messages(source, &[("Result::ok", result_method("ok"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn map_over_result_ok_is_not_flagged() {
        let source = "fn f(items: Vec<R>) { items.into_iter().map(Result::ok); }";

        let messages = messages(source, &[("Result::ok", result_method("ok"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn method_call_of_a_call_expression_returns_none_for_a_function() {
        let tree = parse("fn f() { load(); }", Language::Rust);
        let body = tree.root_node().named_child(0).unwrap();
        let block = body.child_by_field_name("body").unwrap();
        let call = block.named_child(0).unwrap().named_child(0).unwrap();

        let method = MethodCall::of(&call);

        assert!(method.is_none());
    }

    #[test]
    fn ok_followed_by_a_default_of_another_ok_is_not_flagged() {
        let source = "fn f(reply: Reply) -> u8 { reply.ok().unwrap_or(0) }";

        let messages = messages(source, &[("reply.ok", method("sample::Reply::ok"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn ok_followed_by_map_is_not_flagged() {
        let source = "fn f(r: R) -> Option<u8> { r.ok().map(g) }";

        let messages = messages(source, &[("r.ok", result_method("ok"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn ok_followed_by_unwrap_or_default_is_flagged() {
        let source = "fn f(r: R) -> u8 { r.ok().unwrap_or_default() }";

        let messages = messages(
            source,
            &[
                ("r.ok", result_method("ok")),
                (
                    "r.ok().unwrap_or_default",
                    option_method("unwrap_or_default"),
                ),
            ],
        );

        assert_eq!(messages, vec![ok_message(".unwrap_or_default()")]);
    }

    #[test]
    fn ok_followed_by_unwrap_or_else_is_flagged() {
        let source = "fn f(r: R) -> u8 { r.ok().unwrap_or_else(fallback) }";

        let messages = messages(source, &[("r.ok", result_method("ok"))]);

        assert_eq!(messages, vec![ok_message(".unwrap_or_else(..)")]);
    }

    #[test]
    fn ok_followed_by_unwrap_or_is_flagged() {
        let source = "fn f(input: &str) -> u8 { input.parse().ok().unwrap_or(0) }";

        let messages = messages(source, &[("input.parse().ok", result_method("ok"))]);

        assert_eq!(messages, vec![ok_message(".unwrap_or(..)")]);
    }

    #[test]
    fn ok_followed_by_unwrap_or_with_turbofish_is_flagged() {
        let source = "fn f(input: &str) -> u8 { input.parse::<u8>().ok().unwrap_or(0) }";

        let messages = messages(source, &[("input.parse::<u8>().ok", result_method("ok"))]);

        assert_eq!(messages, vec![ok_message(".unwrap_or(..)")]);
    }

    #[test]
    fn ok_followed_by_unwrap_or_without_resolution_is_not_flagged() {
        let source = "fn f(input: &str) -> u8 { input.parse().ok().unwrap_or(0) }";

        let messages = messages(source, &[]);

        assert!(messages.is_empty());
    }

    #[test]
    fn ok_on_a_field_followed_by_unwrap_or_is_not_flagged() {
        let source = "fn f(state: State) -> u8 { state.ok.unwrap_or(0) }";

        let messages = messages(source, &[]);

        assert!(messages.is_empty());
    }

    #[test]
    fn ok_with_question_mark_is_not_flagged() {
        let source = "fn f(r: R) -> Option<u8> { let value = r.ok()?; Some(value) }";

        let messages = messages(source, &[("r.ok", result_method("ok"))]);

        assert!(messages.is_empty());
    }

    #[test]
    fn option_unwrap_or_default_is_not_flagged() {
        let source = "fn f(limit: Option<u8>) -> u8 { limit.unwrap_or_default() }";

        let messages = messages(
            source,
            &[(
                "limit.unwrap_or_default",
                option_method("unwrap_or_default"),
            )],
        );

        assert!(messages.is_empty());
    }

    #[test]
    fn option_unwrap_or_else_with_wildcard_is_not_flagged() {
        let source = "fn f(limit: Option<u8>) -> u8 { limit.unwrap_or_else(|_| 0) }";

        let messages = messages(
            source,
            &[("limit.unwrap_or_else", option_method("unwrap_or_else"))],
        );

        assert!(messages.is_empty());
    }

    #[test]
    fn option_unwrap_or_is_not_flagged() {
        let source =
            "fn f(config: &Config) -> Result<u8, E> { Ok(find_limit(config)?.unwrap_or(8)) }";

        let messages = messages(
            source,
            &[("find_limit(config)?.unwrap_or", option_method("unwrap_or"))],
        );

        assert!(messages.is_empty());
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn reads_returns_the_resolution() {
        let reads = stiles_plugin::DeclaresRules::reads(&DiscardedError);

        assert_eq!(reads, stiles_plugin::Reads::of::<Resolution>());
    }

    #[test]
    fn result_unwrap_or_default_in_a_closure_is_flagged() {
        let source = "fn f(paths: &[Path]) { paths.iter().map(|p| load(p).unwrap_or_default()); }";

        let messages = messages(
            source,
            &[(
                "load(p).unwrap_or_default",
                result_method("unwrap_or_default"),
            )],
        );

        assert_eq!(messages, vec![default_message("`.unwrap_or_default()`")]);
    }

    #[test]
    fn result_unwrap_or_default_is_flagged() {
        let source = "fn f(path: &Path) -> Config { load_config(path).unwrap_or_default() }";

        let messages = messages(
            source,
            &[(
                "load_config(path).unwrap_or_default",
                result_method("unwrap_or_default"),
            )],
        );

        assert_eq!(messages, vec![default_message("`.unwrap_or_default()`")]);
    }

    #[test]
    fn result_unwrap_or_default_with_turbofish_is_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_default::<>() }";

        let messages = messages(
            source,
            &[("r.unwrap_or_default", result_method("unwrap_or_default"))],
        );

        assert_eq!(messages, vec![default_message("`.unwrap_or_default()`")]);
    }

    #[test]
    fn result_unwrap_or_else_with_a_function_is_not_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_else(recover) }";

        let messages = messages(
            source,
            &[("r.unwrap_or_else", result_method("unwrap_or_else"))],
        );

        assert!(messages.is_empty());
    }

    #[test]
    fn result_unwrap_or_else_with_a_named_argument_is_not_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_else(|error| recover(error)) }";

        let messages = messages(
            source,
            &[("r.unwrap_or_else", result_method("unwrap_or_else"))],
        );

        assert!(messages.is_empty());
    }

    #[test]
    fn result_unwrap_or_else_with_a_typed_named_argument_is_not_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_else(|error: Error| recover(error)) }";

        let messages = messages(
            source,
            &[("r.unwrap_or_else", result_method("unwrap_or_else"))],
        );

        assert!(messages.is_empty());
    }

    #[test]
    fn result_unwrap_or_else_with_a_typed_wildcard_is_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_else(|_: Error| 0) }";

        let messages = messages(
            source,
            &[("r.unwrap_or_else", result_method("unwrap_or_else"))],
        );

        assert_eq!(messages, vec![default_message("`.unwrap_or_else(|_| ..)`")]);
    }

    #[test]
    fn result_unwrap_or_else_with_a_wildcard_after_a_comment_is_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_else(| /* any */ _ | 0) }";

        let messages = messages(
            source,
            &[("r.unwrap_or_else", result_method("unwrap_or_else"))],
        );

        assert_eq!(messages, vec![default_message("`.unwrap_or_else(|_| ..)`")]);
    }

    #[test]
    fn result_unwrap_or_else_with_a_wildcard_is_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_else(|_| 0) }";

        let messages = messages(
            source,
            &[("r.unwrap_or_else", result_method("unwrap_or_else"))],
        );

        assert_eq!(messages, vec![default_message("`.unwrap_or_else(|_| ..)`")]);
    }

    #[test]
    fn result_unwrap_or_else_without_a_parameter_is_not_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_else(|| 0) }";

        let messages = messages(
            source,
            &[("r.unwrap_or_else", result_method("unwrap_or_else"))],
        );

        assert!(messages.is_empty());
    }

    #[test]
    fn result_unwrap_or_is_flagged() {
        let source = "fn f(input: &str) -> u8 { input.parse::<u8>().unwrap_or(0) }";

        let messages = messages(
            source,
            &[("input.parse::<u8>().unwrap_or", result_method("unwrap_or"))],
        );

        assert_eq!(messages, vec![default_message("`.unwrap_or(..)`")]);
    }

    #[test]
    fn result_unwrap_without_a_default_is_not_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_else_log() }";

        let messages = messages(
            source,
            &[("r.unwrap_or_else_log", result_method("unwrap_or_else_log"))],
        );

        assert!(messages.is_empty());
    }

    #[test]
    fn trait_method_on_a_result_is_not_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_default() }";
        let fallback = method("sample::traits::Fallback::unwrap_or_default");

        let messages = messages(source, &[("r.unwrap_or_default", fallback)]);

        assert!(messages.is_empty());
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<DiscardedError>();
    }

    #[test]
    fn trait_send_method_call() {
        fn assert_send<T: Send>() {}
        assert_send::<MethodCall<'static>>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<DiscardedError>();
    }

    #[test]
    fn trait_sync_method_call() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<MethodCall<'static>>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<DiscardedError>();
    }

    #[test]
    fn trait_unpin_method_call() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<MethodCall<'static>>();
    }

    #[test]
    fn unwrap_or_default_with_a_resolution_without_a_parent_is_not_flagged() {
        let source = "fn f(r: R) -> u8 { r.unwrap_or_default() }";
        let free = Resolution::builder()
            .kind(DefinitionKind::Function)
            .origin(DefinitionOrigin::SameCrate)
            .krate("sample")
            .path(
                TypePath::builder()
                    .krate("sample")
                    .modules(["helpers"])
                    .name("unwrap_or_default")
                    .build(),
            )
            .build();

        let messages = messages(source, &[("r.unwrap_or_default", free)]);

        assert!(messages.is_empty());
    }

    #[test]
    fn unwrap_or_default_without_resolution_is_not_flagged() {
        let source = "fn f(path: &Path) -> Config { load_config(path).unwrap_or_default() }";

        let messages = messages(source, &[]);

        assert!(messages.is_empty());
    }
}
