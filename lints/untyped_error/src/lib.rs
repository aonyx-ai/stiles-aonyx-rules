use stiles_rust::decorations::{DefinitionKind, ErrorType, FnSignature, Resolution, TypePathRef};
use stiles_rust::{RuleId, RustLintPass, RustLintPassAdapter};
use stiles_types::{DecoratedNode, Diagnostic, LintPass, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project names the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(untyped_error::RULE_ID.as_str(), "lint.untyped-error");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.untyped-error");

/// The definition path of `String`
const STRING: TypePathRef<'static> = TypePathRef::builder()
    .krate("alloc")
    .modules(&["string"])
    .name("String")
    .build();

/// The definition path of `Box`
const BOX: TypePathRef<'static> = TypePathRef::builder()
    .krate("alloc")
    .modules(&["boxed"])
    .name("Box")
    .build();

/// The definition path of `Result`
const RESULT: TypePathRef<'static> = TypePathRef::builder()
    .krate("core")
    .modules(&["result"])
    .name("Result")
    .build();

/// The definition path of the `Error` trait since Rust 1.81
const CORE_ERROR: TypePathRef<'static> = TypePathRef::builder()
    .krate("core")
    .modules(&["error"])
    .name("Error")
    .build();

/// The definition path of the `Error` trait before Rust 1.81
const STD_ERROR: TypePathRef<'static> = TypePathRef::builder()
    .krate("std")
    .modules(&["error"])
    .name("Error")
    .build();

/// Flags an error type that a caller can only print
///
/// A function whose error type is `String`, `&str`, `()`, or
/// `Box<dyn Error>` gives its caller nothing to match on. `String` and `()`
/// also drop the cause. The rule asks for an error type of its own, in the
/// shape that `lint.error-enum-shape` checks.
///
/// The rule reports a function of any visibility, a method, and a method
/// of a trait, with or without a body. It reports `fn main` and test code
/// too, because `anyhow` fits where an error is only printed. It does not
/// report a method in a trait `impl`, because the trait fixes its
/// signature. The rule reports the method of the trait instead. When
/// the trait returns an associated type, such as `Self::Err` of `FromStr`,
/// the impl chooses the error type. The rule then reports the associated
/// type in the impl, when a method of the impl returns it as
/// `Result<_, Self::Err>`. The impl must write the type out, because the
/// decoration shows `Self::Err` as an unnamed type. So the rule stays
/// silent for an alias there, and for a method that writes the concrete
/// type, or `<Self as FromStr>::Err`, in place of `Self::Err`.
///
/// The rule reads the error type from the [`FnSignature`] decoration, and
/// stays silent when the decoration is missing. In a function signature,
/// `String` counts in any spelling, behind a type alias too. The
/// decoration cannot tell `()` and `&str` from any other tuple or
/// reference, or `Box<dyn Error>` from any other box. So the rule reports
/// those three only when the return type writes them as the `E` of
/// `Result<T, E>`. The `Resolution` decoration
/// must also show that `Result`, `Box`, `str`, and `Error` are the ones of
/// the standard library. So the rule stays silent for those three behind a
/// type alias, of the error or of `Result`. It stays silent for a
/// `&mut str` too.
///
/// # Examples
///
/// ```text
/// // DON'T
/// fn read(path: &Path) -> Result<String, String> {
///     fs::read_to_string(path).map_err(|e| e.to_string())
/// }
///
/// // DO
/// fn read(path: &Path) -> Result<String, ReadConfigError> {
///     fs::read_to_string(path).map_err(|source| ReadConfigError::Unreadable { path: path.into(), source })
/// }
/// ```
///
/// The rule reads the signature the Rust provider attaches as a decoration.
/// This example attaches it by hand.
///
/// ```
/// use untyped_error::UntypedError;
/// use stiles_rust::decorations::{ErrorType, FnSignature, ResolvedType, ResultKind, ReturnMode, TypePath};
/// use stiles_testing::{decorate, execute, parse};
/// use stiles_types::{DecorationMap, Language};
///
/// let mut tree = parse("fn read() -> Result<(), String> { Ok(()) }", Language::Rust);
/// let function = tree.root_node().named_child(0).unwrap();
/// let string = TypePath::builder().krate("alloc").modules(["string"]).name("String").build();
/// let signature = FnSignature::builder()
///     .return_type(ResolvedType::new("Result<(), String>".into()).with_result_kind(ResultKind::Result))
///     .error_type(ErrorType::Named(string))
///     .return_mode(ReturnMode::Direct)
///     .build();
/// let mut decorations = DecorationMap::new();
/// decorations.insert(function.id(), signature);
/// decorate(&mut tree, decorations);
/// let mut passes = vec![UntypedError::into_lint_pass()];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
///
/// [`FnSignature`]: stiles_rust::decorations::FnSignature
pub struct UntypedError;

impl UntypedError {
    /// Creates a boxed [`LintPass`] suitable for the stiles pipeline
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let pass = UntypedError::into_lint_pass();
    /// ```
    pub fn into_lint_pass() -> Box<dyn LintPass> {
        Box::new(RustLintPassAdapter::new(Self))
    }
}

impl RustLintPass for UntypedError {
    fn check_function_item(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        check_function(node)
    }

    fn check_function_signature_item(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        check_function(node)
    }

    fn check_impl_item(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        check_trait_impl(node)
    }
}

/// An error type that a caller can only print
#[derive(Copy, Clone)]
enum Untyped {
    String,
    Str,
    Unit,
    BoxedError,
}

impl Untyped {
    /// Returns how a message spells the type
    fn spelling(self) -> &'static str {
        match self {
            Untyped::String => "String",
            Untyped::Str => "&str",
            Untyped::Unit => "()",
            Untyped::BoxedError => "Box<dyn Error>",
        }
    }

    /// Returns whether the error type of the decoration can be this type
    ///
    /// The written `E` sits in a `Result` that resolves to the one of the
    /// standard library. When one provider makes both decorations, they
    /// agree on it. The check keeps a finding from resting on the written
    /// type alone, should the two ever disagree.
    fn agrees_with(self, error_type: &ErrorType) -> bool {
        match self {
            Untyped::String => error_type.is(STRING),
            Untyped::Str | Untyped::Unit => *error_type == ErrorType::Unnamed,
            Untyped::BoxedError => error_type.is(BOX),
        }
    }
}

/// Reports the signature at `node` when its error type is untyped
///
/// A definition and a trait declaration are one position for this rule,
/// because both fix the signature every caller reads.
fn check_function(node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
    if is_in_trait_impl(node) {
        return Vec::new();
    }

    let Some(signature) = node.decoration::<FnSignature>() else {
        return Vec::new();
    };
    let Some(error_type) = signature.error_type() else {
        return Vec::new();
    };
    let Some(return_type) = node.child_by_field_name("return_type") else {
        return Vec::new();
    };
    let Some(untyped) = untyped_error(error_type, &return_type) else {
        return Vec::new();
    };
    let Some(name) = node.child_by_field_name("name") else {
        return Vec::new();
    };

    vec![
        Diagnostic::builder()
            .rule_id(RULE_ID)
            .severity(Severity::Error)
            .message(format!(
                "`{}` returns `{}` as its error, so a caller cannot match on what went wrong; \
                 define an error type as `lint.error-enum-shape` describes it",
                name.text(),
                untyped.spelling()
            ))
            .span(return_type.span())
            .build(),
    ]
}

/// Returns the untyped error that a function with `error_type` returns
///
/// `String` needs only the decoration. The other three need the written
/// `E` of the return type, and a decoration that agrees with it.
fn untyped_error(error_type: &ErrorType, return_type: &DecoratedNode<'_>) -> Option<Untyped> {
    if error_type.is(STRING) {
        return Some(Untyped::String);
    }

    let slot = written_error_slot(return_type)?;
    let untyped = written_untyped_error(&slot)?;
    untyped.agrees_with(error_type).then_some(untyped)
}

/// Reports each associated type of a trait impl that a method returns as an
/// untyped error
///
/// The trait fixes the signature of the method, so the impl chooses the
/// error type only through its associated type. A method of the impl proves
/// that the type is an error when it returns `Result<_, Self::Name>`.
fn check_trait_impl(node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
    if node.child_by_field_name("trait").is_none() {
        return Vec::new();
    }
    let Some(body) = node.child_by_field_name("body") else {
        return Vec::new();
    };
    let items = body.named_children();
    let errors: Vec<(&str, &str)> = items.iter().filter_map(returned_associated_error).collect();

    items
        .iter()
        .filter(|item| item.kind() == "type_item")
        .filter_map(|item| {
            let name = item.child_by_field_name("name")?.text();
            let (_, method) = errors.iter().find(|(associated, _)| *associated == name)?;
            let chosen = item.child_by_field_name("type")?;
            let untyped = written_untyped_error(&chosen)?;

            Some(
                Diagnostic::builder()
                    .rule_id(RULE_ID)
                    .severity(Severity::Error)
                    .message(format!(
                        "`{name}` makes `{}` the error of `{method}`, so a caller cannot match \
                         on what went wrong; define an error type as `lint.error-enum-shape` \
                         describes it",
                        untyped.spelling()
                    ))
                    .span(chosen.span())
                    .build(),
            )
        })
        .collect()
}

/// Returns the associated type and the name of a method that returns
/// `Result<_, Self::Name>`
///
/// The signature decoration shows that the method returns a `Result`.
fn returned_associated_error<'a>(method: &DecoratedNode<'a>) -> Option<(&'a str, &'a str)> {
    method
        .decoration::<FnSignature>()
        .and_then(FnSignature::error_type)?;
    let return_type = method.child_by_field_name("return_type")?;
    let slot = written_error_slot(&return_type)?;
    let path = slot.child_by_field_name("path")?;
    if path.text() != "Self" {
        return None;
    }

    let associated = slot.child_by_field_name("name")?.text();
    let name = method.child_by_field_name("name")?.text();
    Some((associated, name))
}

/// Returns whether the function sits in a trait `impl`
fn is_in_trait_impl(node: &DecoratedNode<'_>) -> bool {
    node.parent()
        .filter(|parent| parent.kind() == "declaration_list")
        .and_then(|list| list.parent())
        .filter(|grandparent| grandparent.kind() == "impl_item")
        .is_some_and(|impl_item| impl_item.child_by_field_name("trait").is_some())
}

/// Returns the written `E` of a return type that is `Result<T, E>`
///
/// The name of the type must resolve to `core::result::Result`, because an
/// alias can take its parameters in another order.
fn written_error_slot<'a>(return_type: &DecoratedNode<'a>) -> Option<DecoratedNode<'a>> {
    let name = return_type.child_by_field_name("type")?;
    if !resolves_to(&name, RESULT) {
        return None;
    }

    let arguments = return_type.child_by_field_name("type_arguments")?;
    types(&arguments).into_iter().nth(1)
}

/// Returns the untyped error that the written type `ty` spells
fn written_untyped_error(ty: &DecoratedNode<'_>) -> Option<Untyped> {
    match ty.kind() {
        "unit_type" => Some(Untyped::Unit),
        "reference_type" => is_shared_str(ty).then_some(Untyped::Str),
        "type_identifier" | "scoped_type_identifier" => {
            resolves_to(ty, STRING).then_some(Untyped::String)
        }
        "generic_type" => is_boxed_error(ty).then_some(Untyped::BoxedError),
        _ => None,
    }
}

/// Returns whether `ty` is a shared reference to `str`, of any lifetime
fn is_shared_str(ty: &DecoratedNode<'_>) -> bool {
    let is_mutable = ty
        .named_children()
        .iter()
        .any(|child| child.kind() == "mutable_specifier");
    if is_mutable {
        return false;
    }

    ty.child_by_field_name("type").is_some_and(|referent| {
        referent.text() == "str"
            && referent
                .decoration::<Resolution>()
                .is_some_and(|resolution| resolution.kind() == DefinitionKind::BuiltinType)
    })
}

/// Returns whether `ty` is `Box<dyn Error>`, with any auto traits and
/// lifetimes beside `Error`
fn is_boxed_error(ty: &DecoratedNode<'_>) -> bool {
    let Some(name) = ty.child_by_field_name("type") else {
        return false;
    };
    if !resolves_to(&name, BOX) {
        return false;
    }
    let Some(arguments) = ty.child_by_field_name("type_arguments") else {
        return false;
    };
    let Some(boxed) = types(&arguments).into_iter().next() else {
        return false;
    };
    let Some(bounds) = trait_object_bounds(&boxed) else {
        return false;
    };

    bounds
        .iter()
        .any(|bound| resolves_to(bound, CORE_ERROR) || resolves_to(bound, STD_ERROR))
}

/// Returns the bounds of a `dyn` type, or [`None`] for any other type
///
/// Tree-sitter nests `dyn A + B + C` to the left, so the `dyn` sits in the
/// first child of the innermost `bounded_type`.
fn trait_object_bounds<'a>(ty: &DecoratedNode<'a>) -> Option<Vec<DecoratedNode<'a>>> {
    match ty.kind() {
        "dynamic_type" => Some(ty.child_by_field_name("trait").into_iter().collect()),
        "bounded_type" => {
            let mut children = types(ty).into_iter();
            let mut bounds = trait_object_bounds(&children.next()?)?;
            bounds.extend(children);
            Some(bounds)
        }
        _ => None,
    }
}

/// Returns the named children of `node` other than comments
fn types<'a>(node: &DecoratedNode<'a>) -> Vec<DecoratedNode<'a>> {
    node.named_children()
        .into_iter()
        .filter(|child| !matches!(child.kind(), "line_comment" | "block_comment"))
        .collect()
}

/// Returns whether the `Resolution` decoration of `name` shows the
/// definition at `path`
fn resolves_to(name: &DecoratedNode<'_>, path: TypePathRef<'_>) -> bool {
    name.decoration::<Resolution>()
        .and_then(Resolution::path)
        .is_some_and(|actual| *actual == path)
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for UntypedError {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<FnSignature>().and::<Resolution>()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [UntypedError]];

#[cfg(test)]
mod tests {
    use stiles_rust::decorations::{
        DefinitionOrigin, ResolvedType, ResultKind, ReturnMode, TypePath,
    };
    use stiles_testing::{assert_diagnostic, assert_no_diagnostics, decorate, execute, parse};
    use stiles_types::{DecoratedTree, DecorationMap, Language};

    use super::*;

    /// Returns the definition path that `definition` spells, such as
    /// `core::result::Result`
    fn path(definition: &str) -> TypePath {
        let segments: Vec<&str> = definition.split("::").collect();
        let (krate, rest) = segments
            .split_first()
            .expect("the path should have a crate");
        let (name, modules) = rest.split_last().expect("the path should have a name");
        TypePath::builder()
            .krate(krate)
            .modules(modules.iter().copied())
            .name(name)
            .build()
    }

    /// Returns the signature of a function that returns a `Result` with
    /// `error` as its `E`
    fn signature(error: ErrorType) -> FnSignature {
        let ret = ResolvedType::new("Result<(), E>".into()).with_result_kind(ResultKind::Result);
        FnSignature::builder()
            .return_type(ret)
            .error_type(error)
            .return_mode(ReturnMode::Direct)
            .build()
    }

    fn string_signature() -> FnSignature {
        signature(ErrorType::Named(path("alloc::string::String")))
    }

    fn unnamed_signature() -> FnSignature {
        signature(ErrorType::Unnamed)
    }

    fn boxed_signature() -> FnSignature {
        signature(ErrorType::Named(path("alloc::boxed::Box")))
    }

    fn local_error_signature() -> FnSignature {
        signature(ErrorType::Named(path("sample::error::ReadConfigError")))
    }

    /// Returns the signature of a function that does not return a `Result`
    fn plain_signature() -> FnSignature {
        FnSignature::builder()
            .return_type(ResolvedType::new("u32".into()))
            .return_mode(ReturnMode::Direct)
            .build()
    }

    fn defined(kind: DefinitionKind, definition: TypePath) -> Resolution {
        let krate = definition.krate().to_owned();
        Resolution::builder()
            .kind(kind)
            .origin(DefinitionOrigin::OtherCrate)
            .krate(&krate)
            .path(definition)
            .build()
    }

    fn builtin() -> Resolution {
        Resolution::builder()
            .kind(DefinitionKind::BuiltinType)
            .origin(DefinitionOrigin::Builtin)
            .build()
    }

    fn alias(name: &str) -> Resolution {
        defined(DefinitionKind::TypeAlias, path(&format!("sample::{name}")))
    }

    /// Returns what the provider resolves the standard names of these tests to
    fn standard_names() -> Vec<(&'static str, Resolution)> {
        let result = defined(DefinitionKind::Enum, path("core::result::Result"));
        let string = defined(DefinitionKind::Struct, path("alloc::string::String"));
        let boxed = defined(DefinitionKind::Struct, path("alloc::boxed::Box"));
        let error = defined(DefinitionKind::Trait, path("core::error::Error"));
        vec![
            ("Result", result.clone()),
            ("std::result::Result", result),
            ("String", string.clone()),
            ("std::string::String", string),
            ("Box", boxed),
            ("Error", error.clone()),
            ("std::error::Error", error.clone()),
            ("core::error::Error", error),
            (
                "Send",
                defined(DefinitionKind::Trait, path("core::marker::Send")),
            ),
            ("str", builtin()),
        ]
    }

    /// Returns the standard names with `overrides` in place of those that
    /// they spell
    fn names_with(overrides: Vec<(&'static str, Resolution)>) -> Vec<(&'static str, Resolution)> {
        let mut names: Vec<(&str, Resolution)> = standard_names()
            .into_iter()
            .filter(|(text, _)| overrides.iter().all(|(other, _)| other != text))
            .collect();
        names.extend(overrides);
        names
    }

    /// Runs the rule on `source` with the decorations the provider would attach
    ///
    /// Every function gets `signature` when one is given, and every type
    /// name that `names` spells gets its resolution. The tests run no
    /// provider, so they attach both by hand.
    fn run_resolving(
        source: &str,
        signature: Option<FnSignature>,
        names: &[(&str, Resolution)],
    ) -> Vec<Diagnostic> {
        let mut tree = parse(source, Language::Rust);
        let mut decorations = DecorationMap::new();
        let mut functions = Vec::new();
        let mut resolved = Vec::new();
        collect(&tree.root_node(), names, &mut functions, &mut resolved);
        if let Some(signature) = signature {
            for id in functions {
                decorations.insert(id, signature.clone());
            }
        }
        for (id, resolution) in resolved {
            decorations.insert(id, resolution);
        }
        decorate(&mut tree, decorations);

        let mut passes = vec![UntypedError::into_lint_pass()];
        execute(&tree, &mut passes)
    }

    fn collect(
        node: &DecoratedNode<'_>,
        names: &[(&str, Resolution)],
        functions: &mut Vec<usize>,
        resolved: &mut Vec<(usize, Resolution)>,
    ) {
        match node.kind() {
            "function_item" | "function_signature_item" => functions.push(node.id()),
            "type_identifier" | "scoped_type_identifier" | "primitive_type" => {
                let found = names.iter().find(|(text, _)| *text == node.text());
                if let Some((_, resolution)) = found {
                    resolved.push((node.id(), resolution.clone()));
                }
            }
            _ => {}
        }
        for child in node.named_children() {
            collect(&child, names, functions, resolved);
        }
    }

    fn run(source: &str, signature: FnSignature) -> Vec<Diagnostic> {
        run_resolving(source, Some(signature), &standard_names())
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        let mut tree = parse(source, Language::Rust);
        let mut decorations = DecorationMap::new();
        for function in documented_functions(&tree) {
            let returned = function
                .child_by_field_name("return_type")
                .expect("the function should return");
            let signature = match returned.text().ends_with(", String>") {
                true => string_signature(),
                false => local_error_signature(),
            };
            decorations.insert(function.id(), signature);
        }
        decorate(&mut tree, decorations);
        execute(&tree, &mut [UntypedError::into_lint_pass()])
    }

    fn documented_functions(tree: &DecoratedTree) -> Vec<DecoratedNode<'_>> {
        let mut pending = vec![tree.root_node()];
        let mut found = Vec::new();
        while let Some(node) = pending.pop() {
            if node.kind() == "function_item" {
                found.push(node);
            }
            pending.extend(node.named_children());
        }
        found
    }

    #[test]
    fn anyhow_result_not_flagged() {
        let error = ErrorType::Named(path("anyhow::Error"));

        let diagnostics = run("fn f() -> anyhow::Result<()> {}", signature(error));

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_boxed_error_flagged() {
        let source = "impl FromStr for P {\n    type Err = Box<dyn Error>;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    /// A constant and a type live in two namespaces, so one name can mean both
    #[test]
    fn associated_const_of_the_same_name_not_flagged() {
        let source = "impl FromStr for P {\n    const Err: () = ();\n    type Err = ParseError;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_error_behind_alias_not_flagged() {
        let source = "impl FromStr for P {\n    type Err = Message;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {}\n}";
        let names = names_with(vec![("Message", alias("Message"))]);

        let diagnostics = run_resolving(source, Some(unnamed_signature()), &names);

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_error_by_bare_name_not_flagged() {
        let source = "impl FromStr for P {\n    type Err = String;\n    fn from_str(s: &str) -> Result<Self, Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_error_flagged_by_name() {
        let source = "impl FromStr for P {\n    type Err = String;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.untyped-error")
            .has_severity(Severity::Error)
            .message_contains("`Err` makes `String` the error of `from_str`");
    }

    #[test]
    fn associated_error_in_inherent_impl_not_flagged() {
        let source = "impl P {\n    type Err = String;\n    fn parse(s: &str) -> Result<Self, Self::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_error_of_another_type_not_flagged() {
        let source = "impl FromStr for P {\n    type Err = String;\n    fn from_str(s: &str) -> Result<Self, Other::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_error_reported_once_for_two_methods() {
        let source = "impl Port for P {\n    type Error = String;\n    fn a(&self) -> Result<(), Self::Error> {}\n    fn b(&self) -> Result<(), Self::Error> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn associated_error_spans_the_chosen_type() {
        let source = "impl FromStr for P {\n    type Err = String;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_diagnostic(&diagnostics[0]).has_span("<test>", 36..42);
    }

    #[test]
    fn associated_error_through_qualified_path_not_flagged() {
        let source = "impl FromStr for P {\n    type Err = String;\n    fn from_str(s: &str) -> Result<Self, <Self as FromStr>::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_error_without_signature_not_flagged() {
        let source = "impl FromStr for P {\n    type Err = String;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {}\n}";

        let diagnostics = run_resolving(source, None, &standard_names());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_str_error_flagged() {
        let source = "impl FromStr for P {\n    type Err = &'static str;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn associated_string_error_flagged() {
        let source = "impl FromStr for P {\n    type Err = String;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn associated_type_other_than_the_error_not_flagged() {
        let source = "impl Port for P {\n    type Output = String;\n    type Error = PortError;\n    fn f(&self) -> Result<(), Self::Error> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_type_that_no_method_returns_as_error_not_flagged() {
        let source =
            "impl Port for P {\n    type Output = String;\n    fn f(&self) -> Self::Output {}\n}";

        let diagnostics = run(source, plain_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn associated_unit_error_flagged() {
        let source = "impl TryFrom<u8> for P {\n    type Error = ();\n    fn try_from(v: u8) -> Result<Self, Self::Error> {}\n}";

        let diagnostics = run(source, unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn async_fn_flagged() {
        let ret = ResolvedType::new("Result<(), ()>".into()).with_result_kind(ResultKind::Result);
        let signature = FnSignature::builder()
            .return_type(ret)
            .error_type(ErrorType::Unnamed)
            .return_mode(ReturnMode::Awaited)
            .build();

        let diagnostics = run("async fn f() -> Result<(), ()> {}", signature);

        assert_eq!(diagnostics.len(), 1);
    }

    /// The rule reads a trait object only where `dyn` spells it
    #[test]
    fn boxed_bare_trait_object_not_flagged() {
        let diagnostics = run(
            "fn f() -> Result<(), Box<Error + Send>> {}",
            boxed_signature(),
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn boxed_concrete_type_not_flagged() {
        let diagnostics = run("fn f() -> Result<(), Box<Error>> {}", boxed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn boxed_error_after_auto_trait_flagged() {
        let diagnostics = run(
            "fn f() -> Result<(), Box<dyn Send + std::error::Error>> {}",
            boxed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn boxed_error_behind_alias_not_flagged() {
        let names = names_with(vec![("BoxError", alias("BoxError"))]);

        let diagnostics = run_resolving(
            "fn f() -> Result<(), BoxError> {}",
            Some(boxed_signature()),
            &names,
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn boxed_error_by_core_path_flagged() {
        let diagnostics = run(
            "fn f() -> Result<(), Box<dyn core::error::Error>> {}",
            boxed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    /// A toolchain before Rust 1.81 defines the trait in `std`
    #[test]
    fn boxed_error_defined_in_std_flagged() {
        let std_error = defined(DefinitionKind::Trait, path("std::error::Error"));
        let names = names_with(vec![("Error", std_error)]);

        let diagnostics = run_resolving(
            "fn f() -> Result<(), Box<dyn Error>> {}",
            Some(boxed_signature()),
            &names,
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn boxed_error_flagged() {
        let diagnostics = run("fn f() -> Result<(), Box<dyn Error>> {}", boxed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn boxed_error_flagged_by_name() {
        let diagnostics = run("fn f() -> Result<(), Box<dyn Error>> {}", boxed_signature());

        assert_diagnostic(&diagnostics[0])
            .message_contains("`f` returns `Box<dyn Error>` as its error");
    }

    #[test]
    fn boxed_error_through_box_alias_not_flagged() {
        let names = names_with(vec![("Boxed", alias("Boxed"))]);

        let diagnostics = run_resolving(
            "fn f() -> Result<(), Boxed<dyn Error>> {}",
            Some(boxed_signature()),
            &names,
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn boxed_error_with_auto_traits_flagged() {
        let diagnostics = run(
            "fn f() -> Result<(), Box<dyn Error + Send + Sync + 'static>> {}",
            boxed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn boxed_local_error_trait_not_flagged() {
        let local = defined(DefinitionKind::Trait, path("sample::Error"));
        let names = names_with(vec![("Error", local)]);

        let diagnostics = run_resolving(
            "fn f() -> Result<(), Box<dyn Error>> {}",
            Some(boxed_signature()),
            &names,
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn comment_in_type_arguments_flagged() {
        let diagnostics = run("fn f() -> Result<(), /* why */ ()> {}", unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn diagnostic_spans_the_return_type() {
        let diagnostics = run("fn f() -> Result<(), String> {}", string_signature());

        assert_diagnostic(&diagnostics[0]).has_span("<test>", 10..28);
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
    fn generic_error_not_flagged() {
        let diagnostics = run(
            "fn f<E>() -> Result<(), E> {}",
            signature(ErrorType::Generic),
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn inherent_method_flagged() {
        let diagnostics = run(
            "impl S {\n    fn f(&self) -> Result<(), String> {}\n}",
            string_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn inherent_method_with_boxed_error_flagged() {
        let diagnostics = run(
            "impl S {\n    fn f(&self) -> Result<(), Box<dyn Error>> {}\n}",
            boxed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn inherent_method_with_str_error_flagged() {
        let diagnostics = run(
            "impl S {\n    fn f(&self) -> Result<(), &str> {}\n}",
            unnamed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn inherent_method_with_unit_error_flagged() {
        let diagnostics = run(
            "impl S {\n    fn f(&self) -> Result<(), ()> {}\n}",
            unnamed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn main_flagged() {
        let diagnostics = run("fn main() -> Result<(), String> {}", string_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn missing_decoration_not_flagged() {
        let diagnostics = run_resolving("fn f() -> Result<(), String> {}", None, &standard_names());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn missing_resolution_not_flagged() {
        let diagnostics = run_resolving(
            "fn f() -> Result<(), ()> {}",
            Some(unnamed_signature()),
            &[],
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn mutable_str_not_flagged() {
        let diagnostics = run("fn f() -> Result<(), &mut str> {}", unnamed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn non_result_not_flagged() {
        let diagnostics = run("fn f() -> u32 {}", plain_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn private_fn_flagged() {
        let diagnostics = run("fn f() -> Result<(), String> {}", string_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn pub_fn_flagged() {
        let diagnostics = run("pub fn f() -> Result<(), String> {}", string_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn reads_returns_the_fn_signature_and_the_resolution() {
        let reads = stiles_plugin::DeclaresRules::reads(&UntypedError);

        assert_eq!(
            reads,
            stiles_plugin::Reads::of::<FnSignature>().and::<Resolution>()
        );
    }

    #[test]
    fn reference_to_other_primitive_not_flagged() {
        let names = names_with(vec![("u8", builtin())]);

        let diagnostics = run_resolving(
            "fn f() -> Result<(), &u8> {}",
            Some(unnamed_signature()),
            &names,
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn result_alias_with_unit_not_flagged() {
        let names = names_with(vec![("Outcome", alias("Outcome"))]);

        let diagnostics = run_resolving(
            "fn f() -> Outcome<(), ()> {}",
            Some(unnamed_signature()),
            &names,
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn result_by_path_flagged() {
        let diagnostics = run(
            "fn f() -> std::result::Result<(), ()> {}",
            unnamed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn shadowed_str_not_flagged() {
        let local = defined(DefinitionKind::Struct, path("sample::str"));
        let names = names_with(vec![("str", local)]);

        let diagnostics = run_resolving(
            "fn f() -> Result<(), &str> {}",
            Some(unnamed_signature()),
            &names,
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn static_str_error_flagged() {
        let diagnostics = run("fn f() -> Result<(), &'static str> {}", unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn str_error_flagged() {
        let diagnostics = run("fn f() -> Result<(), &str> {}", unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn str_error_flagged_by_name() {
        let diagnostics = run("fn f() -> Result<(), &str> {}", unnamed_signature());

        assert_diagnostic(&diagnostics[0]).message_contains("`f` returns `&str` as its error");
    }

    #[test]
    fn string_behind_alias_flagged() {
        let names = names_with(vec![("Fallible", alias("Fallible"))]);

        let diagnostics = run_resolving(
            "fn f() -> Fallible<()> {}",
            Some(string_signature()),
            &names,
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn string_error_flagged() {
        let diagnostics = run("fn f() -> Result<(), String> {}", string_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn string_error_flagged_by_name() {
        let diagnostics = run("fn read() -> Result<(), String> {}", string_signature());

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.untyped-error")
            .has_severity(Severity::Error)
            .message_contains("`read` returns `String` as its error")
            .message_contains("`lint.error-enum-shape`");
    }

    #[test]
    fn test_function_flagged() {
        let diagnostics = run(
            "#[test]\nfn t() -> Result<(), String> {}",
            string_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn trait_declaration_flagged() {
        let diagnostics = run(
            "trait Port {\n    fn f(&self) -> Result<(), ()>;\n}",
            unnamed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn trait_declaration_with_boxed_error_flagged() {
        let diagnostics = run(
            "trait Port {\n    fn f(&self) -> Result<(), Box<dyn Error>>;\n}",
            boxed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn trait_declaration_with_str_error_flagged() {
        let diagnostics = run(
            "trait Port {\n    fn f(&self) -> Result<(), &str>;\n}",
            unnamed_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn trait_declaration_with_string_error_flagged() {
        let diagnostics = run(
            "trait Port {\n    fn f(&self) -> Result<(), String>;\n}",
            string_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn trait_default_method_flagged() {
        let diagnostics = run(
            "trait Port {\n    fn f(&self) -> Result<(), String> {}\n}",
            string_signature(),
        );

        assert_eq!(diagnostics.len(), 1);
    }

    /// The trait fixes the signature, so the report belongs on the trait
    #[test]
    fn trait_impl_method_not_flagged() {
        let diagnostics = run(
            "impl Port for S {\n    fn f(&self) -> Result<(), String> {}\n}",
            string_signature(),
        );

        assert_no_diagnostics(&diagnostics);
    }

    /// The decoration cannot link a written type to the associated type, so
    /// the rule fails open
    #[test]
    fn trait_impl_method_writing_the_concrete_type_not_flagged() {
        let source = "impl FromStr for P {\n    type Err = Message;\n    fn from_str(s: &str) -> Result<Self, String> {}\n}";
        let names = names_with(vec![("Message", alias("Message"))]);

        let diagnostics = run_resolving(source, Some(string_signature()), &names);

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn trait_projection_not_flagged() {
        let diagnostics = run(
            "trait Port {\n    type E;\n    fn f(&self) -> Result<(), Self::E>;\n}",
            unnamed_signature(),
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<UntypedError>();
    }

    #[test]
    fn trait_send_untyped() {
        fn assert_send<T: Send>() {}
        assert_send::<Untyped>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<UntypedError>();
    }

    #[test]
    fn trait_sync_untyped() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<Untyped>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<UntypedError>();
    }

    #[test]
    fn trait_unpin_untyped() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<Untyped>();
    }

    #[test]
    fn typed_error_not_flagged() {
        let diagnostics = run(
            "fn f() -> Result<(), ReadConfigError> {}",
            local_error_signature(),
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn unit_alias_not_flagged() {
        let names = names_with(vec![("Nothing", alias("Nothing"))]);

        let diagnostics = run_resolving(
            "fn f() -> Result<(), Nothing> {}",
            Some(unnamed_signature()),
            &names,
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn unit_error_flagged() {
        let diagnostics = run("fn f() -> Result<(), ()> {}", unnamed_signature());

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn unit_error_flagged_by_name() {
        let diagnostics = run("fn f() -> Result<(), ()> {}", unnamed_signature());

        assert_diagnostic(&diagnostics[0]).message_contains("`f` returns `()` as its error");
    }

    #[test]
    fn written_box_with_unnamed_error_not_flagged() {
        let diagnostics = run(
            "fn f() -> Result<(), Box<dyn Error>> {}",
            unnamed_signature(),
        );

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn written_string_with_unnamed_error_not_flagged() {
        let diagnostics = run("fn f() -> Result<(), String> {}", unnamed_signature());

        assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn written_unit_with_boxed_error_not_flagged() {
        let diagnostics = run("fn f() -> Result<(), ()> {}", boxed_signature());

        assert_no_diagnostics(&diagnostics);
    }
}
