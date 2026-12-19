use stiles_rust::decorations::FnSignature;
use stiles_rust::{RuleId, RustLintPass, RustLintPassAdapter};
use stiles_types::{DecoratedNode, Diagnostic, LintPass, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(cloning_getter::RULE_ID.as_str(), "lint.cloning-getter");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.cloning-getter");

/// The methods that copy a field into a new owned value
///
/// `.to_string()` is not here, because it can format a value that is not
/// a string. No borrow of the field then gives the caller the same value.
const COPYING_METHODS: [&str; 3] = ["clone", "to_owned", "to_vec"];

/// The types whose clone shares the value instead of copying it
const SHARED_OWNERSHIP: [&str; 2] = ["Arc", "Rc"];

/// How the provider shows a type that it could not resolve
const UNRESOLVED: &str = "{unknown}";

/// Flags a getter that returns a copy of its field
///
/// A getter that returns `self.name.clone()` allocates on every call,
/// whether the caller needs an owned value or only reads it. A getter
/// returns a borrow instead, such as `&str`, `&[T]`, or `Option<&T>`, and
/// leaves the copy to the caller that needs one.
///
/// The rule reports a method that takes `&self` and whose body is only
/// `self.<field>.clone()`, `self.<field>.to_owned()`, or
/// `self.<field>.to_vec()`. A field of a tuple struct, such as `self.0`,
/// counts too. `.to_string()` does not count, because it can format a
/// value that is not a string.
///
/// The rule skips a getter that returns an `Arc` or an `Rc`. Sharing
/// ownership is a normal job of a getter, and the clone of a reference
/// count is cheap. The rule reads the return type from the [`FnSignature`]
/// decoration. It stays silent when the decoration is missing, or when the
/// provider could not resolve the return type. It cannot then rule out an
/// `Arc`. It knows an `Arc` or an `Rc` by its name alone, so it also
/// skips a type of another crate with one of those names.
///
/// The rule skips a method in a trait `impl`, because the trait fixes the
/// return type there. The rule does not prove that the field is not `Copy`.
/// Clippy's `clone_on_copy` reports `.clone()` on a `Copy` field, and its
/// fix leaves this rule nothing to report.
///
/// # Examples
///
/// ```text
/// // DON'T
/// impl Team {
///     pub fn name(&self) -> String {
///         self.name.clone()
///     }
/// }
///
/// // DO
/// impl Team {
///     pub fn name(&self) -> &str {
///         &self.name
///     }
/// }
/// ```
///
/// The rule reads the signature the Rust provider attaches as a decoration.
/// This example attaches it by hand.
///
/// ```
/// use cloning_getter::CloningGetter;
/// use stiles_rust::decorations::{FnSignature, ResolvedType, ReturnMode};
/// use stiles_testing::{decorate, execute, parse};
/// use stiles_types::{DecorationMap, Language};
///
/// let mut tree = parse(
///     "impl Team {\n    fn name(&self) -> String {\n        self.name.clone()\n    }\n}",
///     Language::Rust,
/// );
/// let function = tree
///     .root_node()
///     .named_child(0)
///     .and_then(|item| item.child_by_field_name("body"))
///     .and_then(|body| body.named_child(0))
///     .unwrap();
/// let signature = FnSignature::builder()
///     .return_type(ResolvedType::new("String".into()))
///     .return_mode(ReturnMode::Direct)
///     .build();
/// let mut decorations = DecorationMap::new();
/// decorations.insert(function.id(), signature);
/// decorate(&mut tree, decorations);
/// let mut passes = vec![CloningGetter::into_lint_pass()];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
///
/// [`FnSignature`]: stiles_rust::decorations::FnSignature
pub struct CloningGetter;

impl CloningGetter {
    /// Creates a boxed [`LintPass`] suitable for the stiles pipeline
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let pass = CloningGetter::into_lint_pass();
    /// ```
    pub fn into_lint_pass() -> Box<dyn LintPass> {
        Box::new(RustLintPassAdapter::new(Self))
    }
}

impl RustLintPass for CloningGetter {
    fn check_function_item(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        check_function(node)
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for CloningGetter {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<FnSignature>()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [CloningGetter]];

/// Reports the function at `node` when it is a getter that copies its field
fn check_function(node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
    if !takes_shared_self(node) {
        return Vec::new();
    }
    let Some(call) = copied_field(node) else {
        return Vec::new();
    };
    if is_in_trait_impl(node) {
        return Vec::new();
    }

    let Some(signature) = node.decoration::<FnSignature>() else {
        return Vec::new();
    };
    let Some(return_type) = signature.return_type() else {
        return Vec::new();
    };
    let name = type_name(return_type.display());
    if name == UNRESOLVED || SHARED_OWNERSHIP.contains(&name) {
        return Vec::new();
    }

    vec![
        Diagnostic::builder()
            .rule_id(RULE_ID)
            .severity(Severity::Error)
            .message(format!(
                "getters return a borrow, not a copy: `{}` copies the field on every call; \
                 return a borrow of it, such as `&str`, `&[T]`, or `Option<&T>`, and leave the \
                 copy to the caller that needs one",
                call.text()
            ))
            .span(call.span())
            .build(),
    ]
}

/// Returns whether the first parameter of the function is `&self`
///
/// `&'a self` counts too. `&mut self` does not, and neither does `self` by
/// value.
fn takes_shared_self(function: &DecoratedNode<'_>) -> bool {
    let Some(parameters) = function.child_by_field_name("parameters") else {
        return false;
    };
    let Some(first) = code_children(&parameters).into_iter().next() else {
        return false;
    };
    if first.kind() != "self_parameter" {
        return false;
    }

    let is_mutable = first
        .named_children()
        .iter()
        .any(|child| child.kind() == "mutable_specifier");
    first.text().starts_with('&') && !is_mutable
}

/// Returns the call that copies a field when it is the whole body of the
/// function, such as `self.name.clone()`
///
/// The body holds one expression and no statement. The expression calls
/// one of the copying methods without arguments on `self.<field>`. Only a
/// field expression has a `field`, so its lookup rules out a call of
/// another shape.
fn copied_field<'a>(function: &DecoratedNode<'a>) -> Option<DecoratedNode<'a>> {
    let body = function.child_by_field_name("body")?;
    let [call] = code_children(&body).try_into().ok()?;
    if call.kind() != "call_expression" {
        return None;
    }

    let arguments = call.child_by_field_name("arguments")?;
    if !code_children(&arguments).is_empty() {
        return None;
    }

    let method = call.child_by_field_name("function")?;
    let name = method.child_by_field_name("field")?;
    if !COPYING_METHODS.contains(&name.text()) {
        return None;
    }

    let field = method.child_by_field_name("value")?;
    if field.kind() != "field_expression" {
        return None;
    }
    let receiver = field.child_by_field_name("value")?;
    if receiver.kind() != "self" {
        return None;
    }

    Some(call)
}

/// Returns whether the function sits in a trait `impl`
///
/// A function in an `impl` sits in its body, so the `impl` is the parent
/// of the parent of the function.
fn is_in_trait_impl(node: &DecoratedNode<'_>) -> bool {
    node.parent()
        .and_then(|list| list.parent())
        .filter(|grandparent| grandparent.kind() == "impl_item")
        .is_some_and(|impl_item| impl_item.child_by_field_name("trait").is_some())
}

/// Returns the name of the type that `display` shows, without its path
/// and its arguments
///
/// The provider shows a type by its name and its arguments, such as
/// `Arc<Inner>`. A path in front of the name, such as `std::sync::Arc`,
/// is dropped too.
fn type_name(display: &str) -> &str {
    let head = display.split('<').next().unwrap_or_default();
    head.rsplit("::").next().unwrap_or_default().trim()
}

/// Returns the named children of `node` other than comments
fn code_children<'a>(node: &DecoratedNode<'a>) -> Vec<DecoratedNode<'a>> {
    node.named_children()
        .into_iter()
        .filter(|child| !matches!(child.kind(), "line_comment" | "block_comment"))
        .collect()
}

#[cfg(test)]
mod tests {
    use stiles_rust::decorations::{ResolvedType, ReturnMode};
    use stiles_testing::{assert_diagnostic, assert_no_diagnostics, decorate, execute, parse};
    use stiles_types::{DecorationMap, Language};

    use super::*;

    /// Returns the signature the provider records for a return type that it
    /// shows as `display`
    fn signature(display: &str) -> FnSignature {
        FnSignature::builder()
            .return_type(ResolvedType::new(display.into()))
            .return_mode(ReturnMode::Direct)
            .build()
    }

    /// Runs the rule on `source` with the decorations the provider would
    /// attach
    ///
    /// Every function gets the signature that `signature_of` returns for
    /// it, if any. The tests run no provider, so they attach it by hand.
    fn run_decorated(
        source: &str,
        signature_of: impl Fn(&DecoratedNode<'_>) -> Option<FnSignature>,
    ) -> Vec<Diagnostic> {
        let mut tree = parse(source, Language::Rust);
        assert!(!tree.root_node().has_error(), "{source}");
        let mut decorations = DecorationMap::new();
        let mut pending = vec![tree.root_node()];
        while let Some(node) = pending.pop() {
            if node.kind() == "function_item"
                && let Some(signature) = signature_of(&node)
            {
                decorations.insert(node.id(), signature);
            }
            pending.extend(node.named_children());
        }
        decorate(&mut tree, decorations);

        let mut passes = vec![CloningGetter::into_lint_pass()];
        execute(&tree, &mut passes)
    }

    /// Runs the rule with each return type shown as the function writes it
    fn run(source: &str) -> Vec<Diagnostic> {
        run_decorated(source, |function| {
            let written = function.child_by_field_name("return_type")?;
            Some(signature(written.text()))
        })
    }

    /// Returns the text of each span that the rule reports in `source`
    fn flagged(source: &str) -> Vec<String> {
        run(source)
            .iter()
            .map(|diagnostic| {
                let span = diagnostic.span();
                source[span.start()..span.end()].to_owned()
            })
            .collect()
    }

    /// Wraps `method` in an inherent `impl` block
    fn inherent(method: &str) -> String {
        format!("impl Team {{\n    {method}\n}}\n")
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        run(source)
    }

    #[test]
    fn arc_behind_an_alias_not_flagged() {
        let source = inherent("fn inner(&self) -> Shared { self.inner.clone() }");

        let diagnostics = run_decorated(&source, |_| Some(signature("Arc<Inner>")));

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn arc_getter_not_flagged() {
        let source = inherent("fn inner(&self) -> Arc<Inner> { self.inner.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn arc_getter_with_a_path_not_flagged() {
        let source = inherent("fn inner(&self) -> std::sync::Arc<Inner> { self.inner.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn associated_function_without_parameters_not_flagged() {
        let source = inherent("fn name() -> String { self.name.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn associated_function_without_self_not_flagged() {
        let source = inherent("fn name(team: &Team) -> String { self.name.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn call_with_an_argument_not_flagged() {
        let source = inherent("fn name(&self) -> String { self.name.clone(1) }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn clone_of_a_nested_field_not_flagged() {
        let source = inherent("fn name(&self) -> String { self.config.name.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn clone_of_another_value_not_flagged() {
        let source = inherent("fn name(&self) -> String { other.name.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn clone_of_self_not_flagged() {
        let source = inherent("fn copy(&self) -> Team { self.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn clone_with_a_comment_in_the_body_flagged() {
        let source = inherent("fn name(&self) -> String {\n// the name\nself.name.clone() }");

        assert_eq!(flagged(&source), ["self.name.clone()"]);
    }

    #[test]
    fn diagnostic_carries_the_rule_and_the_advice() {
        let source = inherent("fn name(&self) -> String { self.name.clone() }");

        let diagnostics = run(&source);

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.cloning-getter")
            .has_severity(Severity::Error)
            .message_contains(
                "getters return a borrow, not a copy: `self.name.clone()` copies the field on \
                 every call; return a borrow of it, such as `&str`, `&[T]`, or `Option<&T>`, and \
                 leave the copy to the caller that needs one",
            );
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
    fn getter_with_a_lifetime_on_self_flagged() {
        let source = inherent("fn name<'a>(&'a self) -> String { self.name.clone() }");

        assert_eq!(flagged(&source), ["self.name.clone()"]);
    }

    #[test]
    fn getter_with_an_unresolved_argument_flagged() {
        let source = inherent("fn ids(&self) -> Vec<Id> { self.ids.clone() }");

        let diagnostics = run_decorated(&source, |_| Some(signature("Vec<{unknown}>")));

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn getter_with_an_unresolved_return_type_not_flagged() {
        let source = inherent("fn handle(&self) -> Handle { self.handle.clone() }");

        let diagnostics = run_decorated(&source, |_| Some(signature("{unknown}")));

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn getter_without_a_return_type_in_the_signature_not_flagged() {
        let source = inherent("fn name(&self) -> String { self.name.clone() }");

        let diagnostics = run_decorated(&source, |_| {
            Some(
                FnSignature::builder()
                    .return_mode(ReturnMode::Opaque)
                    .build(),
            )
        });

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn getter_without_a_signature_not_flagged() {
        let source = inherent("fn name(&self) -> String { self.name.clone() }");

        let diagnostics = run_decorated(&source, |_| None);

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn method_called_on_a_match_of_self_not_flagged() {
        let source = inherent("fn name(&self) -> String { match self { _ => n }.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn method_in_a_trait_impl_not_flagged() {
        let source =
            "impl Named for Team {\n    fn name(&self) -> String { self.name.clone() }\n}\n";

        assert_no_diagnostics(&run(source));
    }

    #[test]
    fn method_taking_mut_self_not_flagged() {
        let source = inherent("fn name(&mut self) -> String { self.name.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn method_taking_self_by_value_not_flagged() {
        let source = inherent("fn name(self) -> String { self.name.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn method_with_a_statement_before_the_clone_not_flagged() {
        let source = inherent("fn name(&self) -> String { log(); self.name.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn method_with_another_call_not_flagged() {
        let source = inherent("fn name(&self) -> String { self.name.trim() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn rc_getter_not_flagged() {
        let source = inherent("fn inner(&self) -> Rc<Inner> { self.inner.clone() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn to_owned_flagged() {
        let source = inherent("fn name(&self) -> String { self.name.to_owned() }");

        assert_eq!(flagged(&source), ["self.name.to_owned()"]);
    }

    #[test]
    fn to_string_not_flagged() {
        let source = inherent("fn name(&self) -> String { self.name.to_string() }");

        assert_no_diagnostics(&run(&source));
    }

    #[test]
    fn to_vec_flagged() {
        let source = inherent("fn ids(&self) -> Vec<Id> { self.ids.to_vec() }");

        assert_eq!(flagged(&source), ["self.ids.to_vec()"]);
    }

    #[test]
    fn trait_auto_cloning_getter() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<CloningGetter>();
    }

    #[test]
    fn tuple_field_clone_flagged() {
        let source = "impl Name {\n    fn get(&self) -> String { self.0.clone() }\n}\n";

        assert_eq!(flagged(source), ["self.0.clone()"]);
    }

    #[test]
    fn type_with_arc_in_its_name_flagged() {
        let source = inherent("fn inner(&self) -> MyArc<Inner> { self.inner.clone() }");

        assert_eq!(flagged(&source), ["self.inner.clone()"]);
    }
}
