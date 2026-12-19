#[cfg(feature = "plugin")]
use stiles_rust::ReadsTestCode as _;
use stiles_rust::{RuleId, RustLintPass, is_test_code, language};
use stiles_types::{DecoratedNode, Diagnostic, Severity};
use tree_sitter::{Node, Parser};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(weak_assertion::RULE_ID.as_str(), "lint.weak-assertion");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.weak-assertion");

/// Flags an assertion in a test that passes for almost every wrong answer
///
/// `assert!(result.is_ok())` holds for any value inside the `Ok`, so it
/// passes when the code returns the wrong value. `assert!(result.is_err())`
/// passes for the wrong error, and `assert!(!items.is_empty())` passes for
/// the wrong contents. A test takes the value in its Act step, with
/// `.expect()` or `.expect_err()`, and compares it whole with `assert_eq!`
/// when it carries data. That keeps one assertion per test, as
/// `lint.multi-assert-test` asks.
///
/// The rule reports an `assert!` or a `debug_assert!` whose condition is one
/// of these:
///
/// - `.is_ok()`, `.is_err()`, or `.is_some()`
/// - `!….is_empty()`, `.len() > 0`, `.len() != 0`, or `.len() >= 1`
///
/// The same check in another form counts too. A `!` turns `.is_ok()` into
/// `.is_err()` and `.is_none()` into `.is_some()`. A comparison with `true`
/// or `false` works as the condition itself or as its negation, also in
/// `assert_eq!` and `assert_ne!`, so `assert_eq!(x.is_ok(), true)` counts. A
/// comparison of a length with a plain `0` or `1` counts with the literal on
/// either side, and `assert_ne!(v.len(), 0)` counts. A literal with a suffix,
/// such as `0usize`, keeps the rule silent. `matches!` with `Ok(_)`,
/// `Err(_)`, `Some(_)`, or the same patterns with `..`, works as the method
/// of the same name. `matches!` with `None` works as `.is_none()`.
///
/// `.is_none()` and `.is_empty()` check an exact value, because there is one
/// `None` and one empty collection, so the rule leaves them alone. A
/// condition that does more than one check, such as `a.is_ok() && b`, stays
/// too, and so does a `matches!` with a guard or another pattern.
///
/// The rule goes by method names, because stiles 0.9 attaches no type to an
/// expression inside the arguments of a macro. So it also reports
/// `.is_ok()` on a `Result<(), E>` and `.is_err()` on an error type that
/// carries no data. It reports a method of another type with one of these
/// names too. For a value without data, the Act step takes it with
/// `.expect()` or `.expect_err()`, and the test needs no assertion after it.
/// A test can also compare the whole result, as `assert_eq!(result, Ok(()))`
/// does.
///
/// The rule reads only test code, which the Rust provider marks with the
/// `TestCode` decoration, such as a test function or a `cfg(test)` module.
/// A file is test code too when its kinds are only integration tests and
/// benches. A `debug_assert!` in shipped code stays. An assertion inside
/// the argument of another macro, such as `proptest!`, is invisible to the
/// rule, because tree-sitter does not parse it as code.
///
/// # Examples
///
/// ```text
/// // DON'T
/// #[test]
/// fn find_user_with_unknown_name_returns_error() {
///     let store = store();
///
///     let result = find_user(&store, "carol");
///
///     assert!(result.is_err());
/// }
///
/// // DO
/// #[test]
/// fn find_user_with_unknown_name_returns_not_found() {
///     let store = store();
///
///     let error = find_user(&store, "carol").expect_err("find an unknown user");
///
///     assert_eq!(error, FindUserError::NotFound);
/// }
/// ```
///
/// The rule reads which code is test code, which the Rust provider attaches
/// as decorations. This example attaches it by hand.
///
/// ```
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::TestCode;
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
/// use weak_assertion::WeakAssertion;
///
/// let mut tree = parse("#[test]\nfn t() { assert!(parse(\"1\").is_ok()); }", Language::Rust);
/// let function = tree.root_node().named_child(1).unwrap().id();
/// tree.decorations_mut().insert(function, TestCode::Marked);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(WeakAssertion::new()));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct WeakAssertion {
    parser: Parser,
}

impl WeakAssertion {
    /// Creates the rule and the parser that reads the arguments of an
    /// assertion
    ///
    /// # Panics
    ///
    /// Panics if the Rust grammar does not load.
    ///
    /// # Examples
    ///
    /// ```
    /// use weak_assertion::WeakAssertion;
    ///
    /// let rule = WeakAssertion::new();
    /// ```
    pub fn new() -> Self {
        let mut parser = Parser::new();
        parser
            .set_language(&language())
            .expect("the bundled Rust grammar should load");
        Self { parser }
    }
}

impl Default for WeakAssertion {
    fn default() -> Self {
        Self::new()
    }
}

impl RustLintPass for WeakAssertion {
    fn check_macro_invocation(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let Some(form) = node
            .child_by_field_name("macro")
            .and_then(|name| last_segment(&name))
            .and_then(Form::of)
        else {
            return Vec::new();
        };
        let Some(arguments) = node
            .named_children()
            .into_iter()
            .find(|child| child.kind() == "token_tree")
        else {
            return Vec::new();
        };
        if !is_test_code(node) {
            return Vec::new();
        }
        let Some(accepted) = accepted(&mut self.parser, form, arguments.text()) else {
            return Vec::new();
        };

        vec![
            Diagnostic::builder()
                .rule_id(RULE_ID)
                .severity(Severity::Error)
                .message(accepted.message())
                .span(node.span())
                .build(),
        ]
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for WeakAssertion {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::none().and_test_code()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [WeakAssertion::new()]];

/// The assertion macros that the rule reads
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum Form {
    /// `assert!` and `debug_assert!`, which check one condition
    Condition,
    /// `assert_eq!` and `debug_assert_eq!`
    Equal,
    /// `assert_ne!` and `debug_assert_ne!`
    NotEqual,
}

impl Form {
    /// Returns the form of the assertion macro by this name
    fn of(name: &str) -> Option<Self> {
        match name.strip_prefix("debug_").unwrap_or(name) {
            "assert" => Some(Form::Condition),
            "assert_eq" => Some(Form::Equal),
            "assert_ne" => Some(Form::NotEqual),
            _ => None,
        }
    }
}

/// A check that a method such as `.is_ok()` makes on its receiver
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum Check {
    /// `.is_ok()`
    Success,
    /// `.is_err()`
    Failure,
    /// `.is_some()`
    Presence,
    /// `.is_none()`
    Absence,
    /// `.is_empty()`
    Emptiness,
}

impl Check {
    /// Returns the check of the method by this name
    fn of(method: &str) -> Option<Self> {
        match method {
            "is_ok" => Some(Check::Success),
            "is_err" => Some(Check::Failure),
            "is_some" => Some(Check::Presence),
            "is_none" => Some(Check::Absence),
            "is_empty" => Some(Check::Emptiness),
            _ => None,
        }
    }

    /// Returns what an assertion passes for when it requires this check to
    /// give `outcome`, or [`None`] when only one value passes
    ///
    /// [`None`]: std::option::Option::None
    fn accepts(self, outcome: Truth) -> Option<AcceptsAny> {
        match (self, outcome) {
            (Check::Success, Truth::True) => Some(AcceptsAny::OkValue),
            (Check::Success, Truth::False) => Some(AcceptsAny::Error),
            (Check::Failure, Truth::True) => Some(AcceptsAny::Error),
            (Check::Failure, Truth::False) => Some(AcceptsAny::OkValue),
            (Check::Presence, Truth::True) => Some(AcceptsAny::SomeValue),
            (Check::Presence, Truth::False) => None,
            (Check::Absence, Truth::True) => None,
            (Check::Absence, Truth::False) => Some(AcceptsAny::SomeValue),
            (Check::Emptiness, Truth::True) => None,
            (Check::Emptiness, Truth::False) => Some(AcceptsAny::Contents),
        }
    }
}

/// The value that an assertion requires of a condition
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum Truth {
    True,
    False,
}

impl Truth {
    /// Returns the other value, as `!` does
    fn negated(self) -> Self {
        match self {
            Truth::True => Truth::False,
            Truth::False => Truth::True,
        }
    }

    /// Returns whether the two values are the same, as `==` on two `bool`
    /// values does
    fn agrees_with(self, other: Truth) -> Self {
        match self == other {
            true => Truth::True,
            false => Truth::False,
        }
    }
}

/// An operator that compares two values
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Comparison {
    /// Returns the comparison that `operator` makes, or [`None`] when it
    /// compares nothing, as `&&` does
    ///
    /// [`None`]: std::option::Option::None
    fn of(operator: &str) -> Option<Self> {
        match operator {
            "==" => Some(Comparison::Equal),
            "!=" => Some(Comparison::NotEqual),
            "<" => Some(Comparison::Less),
            "<=" => Some(Comparison::LessOrEqual),
            ">" => Some(Comparison::Greater),
            ">=" => Some(Comparison::GreaterOrEqual),
            _ => None,
        }
    }

    /// Returns the comparison that holds with the sides swapped
    fn mirrored(self) -> Self {
        match self {
            Comparison::Equal => Comparison::Equal,
            Comparison::NotEqual => Comparison::NotEqual,
            Comparison::Less => Comparison::Greater,
            Comparison::LessOrEqual => Comparison::GreaterOrEqual,
            Comparison::Greater => Comparison::Less,
            Comparison::GreaterOrEqual => Comparison::LessOrEqual,
        }
    }
}

/// The wrong answers that a weak assertion lets pass
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum AcceptsAny {
    /// Any value inside an `Ok`
    OkValue,
    /// Any error
    Error,
    /// Any value inside a `Some`
    SomeValue,
    /// Any contents of a collection that is not empty
    Contents,
}

impl AcceptsAny {
    /// Returns the message of the finding
    ///
    /// A value inside an `Ok` or a `Some`, and an error, can carry no data,
    /// such as the `()` of a `Result<(), E>`. Such a value needs no
    /// comparison, so the message asks for one only when the value carries
    /// data.
    fn message(self) -> &'static str {
        match self {
            AcceptsAny::OkValue => {
                "this assertion passes for any value inside the `Ok`; take the value in the Act \
                 step with `.expect()`, and compare it whole with `assert_eq!` when it carries \
                 data"
            }
            AcceptsAny::Error => {
                "this assertion passes for any error; take the error in the Act step with \
                 `.expect_err()`, and compare it whole with `assert_eq!` when it carries data"
            }
            AcceptsAny::SomeValue => {
                "this assertion passes for any value inside the `Some`; take the value in the \
                 Act step with `.expect()`, and compare it whole with `assert_eq!` when it \
                 carries data"
            }
            AcceptsAny::Contents => {
                "this assertion passes for any contents; take the value in the Act step and \
                 compare it whole with `assert_eq!`"
            }
        }
    }
}

/// Returns what the assertion with `arguments` lets pass, or [`None`] when
/// it checks an exact value or the rule cannot read it
///
/// Tree-sitter leaves the arguments of a macro as tokens, so the function
/// parses them as the arguments of a call inside a probe function. The
/// macro may wrap its arguments in parentheses, brackets, or braces, and
/// the call takes them in parentheses. Arguments that do not parse as
/// expressions keep the rule silent.
///
/// [`None`]: std::option::Option::None
fn accepted(parser: &mut Parser, form: Form, arguments: &str) -> Option<AcceptsAny> {
    let inner = arguments.get(1..arguments.len().checked_sub(1)?)?;
    let source = format!("fn __stiles_probe() {{\n__stiles_assert({inner});\n}}\n");
    let tree = parser.parse(&source, None)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    let call = root
        .named_child(0)?
        .child_by_field_name("body")?
        .named_child(0)?
        .named_child(0)?;
    let arguments = code_children(call.child_by_field_name("arguments")?);

    let (check, outcome) = match (form, arguments.as_slice()) {
        (Form::Condition, [condition, ..]) => required(&source, *condition, Truth::True)?,
        (Form::Equal, [left, right, ..]) => {
            compared(&source, *left, Comparison::Equal, *right, Truth::True)?
        }
        (Form::NotEqual, [left, right, ..]) => {
            compared(&source, *left, Comparison::NotEqual, *right, Truth::True)?
        }
        _ => return None,
    };
    check.accepts(outcome)
}

/// Returns the check that `expression` makes and the outcome that the
/// assertion requires of it, when the assertion requires `expression` to
/// be `outcome`
fn required(source: &str, expression: Node<'_>, outcome: Truth) -> Option<(Check, Truth)> {
    match expression.kind() {
        "parenthesized_expression" => required(source, only_child(expression)?, outcome),
        "unary_expression" => {
            if expression.child(0)?.kind() != "!" {
                return None;
            }
            required(source, only_child(expression)?, outcome.negated())
        }
        "binary_expression" => compared(
            source,
            expression.child_by_field_name("left")?,
            Comparison::of(expression.child_by_field_name("operator")?.kind())?,
            expression.child_by_field_name("right")?,
            outcome,
        ),
        "call_expression" => Some((Check::of(method_name(source, expression)?)?, outcome)),
        "macro_invocation" => Some((matched(source, expression)?, outcome)),
        _ => None,
    }
}

/// Returns the check that `left comparison right` makes and the outcome
/// that the assertion requires of it, when the assertion requires the
/// comparison to be `outcome`
///
/// A comparison with `true` or `false` is the other side itself, or its
/// negation. A comparison of a length with `0` or `1` is `.is_empty()` or
/// its negation.
fn compared(
    source: &str,
    left: Node<'_>,
    comparison: Comparison,
    right: Node<'_>,
    outcome: Truth,
) -> Option<(Check, Truth)> {
    if let Some(literal) = boolean(source, right) {
        return equal_to(source, left, comparison, literal, outcome);
    }
    if let Some(literal) = boolean(source, left) {
        return equal_to(source, right, comparison, literal, outcome);
    }
    if is_length(source, left) {
        let empty = empty_when(comparison, text(source, right))?;
        return Some((Check::Emptiness, empty.agrees_with(outcome)));
    }
    if is_length(source, right) {
        let empty = empty_when(comparison.mirrored(), text(source, left))?;
        return Some((Check::Emptiness, empty.agrees_with(outcome)));
    }
    None
}

/// Returns the check that `operand comparison literal` makes and the
/// outcome that the assertion requires of `operand`
fn equal_to(
    source: &str,
    operand: Node<'_>,
    comparison: Comparison,
    literal: Truth,
    outcome: Truth,
) -> Option<(Check, Truth)> {
    match comparison {
        Comparison::Equal => required(source, operand, literal.agrees_with(outcome)),
        Comparison::NotEqual => required(source, operand, literal.agrees_with(outcome).negated()),
        Comparison::Less
        | Comparison::LessOrEqual
        | Comparison::Greater
        | Comparison::GreaterOrEqual => None,
    }
}

/// Returns whether `length comparison literal` holds exactly when the
/// collection is empty, or [`None`] when it is no check of emptiness
///
/// [`None`]: std::option::Option::None
fn empty_when(comparison: Comparison, literal: &str) -> Option<Truth> {
    match (comparison, literal) {
        (Comparison::Equal, "0") | (Comparison::LessOrEqual, "0") | (Comparison::Less, "1") => {
            Some(Truth::True)
        }
        (Comparison::NotEqual, "0")
        | (Comparison::Greater, "0")
        | (Comparison::GreaterOrEqual, "1") => Some(Truth::False),
        _ => None,
    }
}

/// Returns the value of a `true` or `false` literal
fn boolean(source: &str, node: Node<'_>) -> Option<Truth> {
    if node.kind() != "boolean_literal" {
        return None;
    }
    match text(source, node) {
        "true" => Some(Truth::True),
        _ => Some(Truth::False),
    }
}

/// Returns whether `node` is a call of `.len()` without arguments
fn is_length(source: &str, node: Node<'_>) -> bool {
    method_name(source, node) == Some("len")
}

/// Returns the name of the method that `call` calls without arguments,
/// such as `is_ok` for `result.is_ok()`, or [`None`] when `call` is no
/// such call
///
/// [`None`]: std::option::Option::None
fn method_name<'a>(source: &'a str, call: Node<'_>) -> Option<&'a str> {
    let function = call.child_by_field_name("function")?;
    let arguments = call.child_by_field_name("arguments")?;
    if !code_children(arguments).is_empty() {
        return None;
    }
    Some(text(source, function.child_by_field_name("field")?))
}

/// Returns the check that a `matches!` call makes, when its pattern is one
/// variant of `Result` or `Option` with nothing inside it that it compares
///
/// The arguments of `matches!` stay tokens in the probe too. The pattern
/// is every token after the first comma at the top level, inside the
/// delimiters. It counts when it is `None`, or `Ok`, `Err`, or `Some` with
/// `(_)` or `(..)`. A guard or a second pattern keeps the rule silent.
fn matched(source: &str, invocation: Node<'_>) -> Option<Check> {
    let name = invocation.child_by_field_name("macro")?;
    if probe_last_segment(source, name)? != "matches" {
        return None;
    }
    let mut cursor = invocation.walk();
    let tokens = invocation
        .named_children(&mut cursor)
        .find(|child| child.kind() == "token_tree")?;
    let mut cursor = tokens.walk();
    let tokens: Vec<Node<'_>> = tokens.children(&mut cursor).collect();
    let [_open, inner @ .., _close] = tokens.as_slice() else {
        return None;
    };
    let comma = inner.iter().position(|token| token.kind() == ",")?;
    let pattern = match &inner[comma + 1..] {
        [pattern @ .., last] if last.kind() == "," => pattern,
        pattern => pattern,
    };

    match pattern {
        [variant] if text(source, *variant) == "None" => Some(Check::Absence),
        [variant, fields] if is_wildcard(source, *fields) => match text(source, *variant) {
            "Ok" => Some(Check::Success),
            "Err" => Some(Check::Failure),
            "Some" => Some(Check::Presence),
            _ => None,
        },
        _ => None,
    }
}

/// Returns whether the token `fields` is `(_)` or `(..)`
fn is_wildcard(source: &str, fields: Node<'_>) -> bool {
    let inner: String = text(source, fields)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    inner == "(_)" || inner == "(..)"
}

/// Returns the one expression inside a parenthesized or a unary expression
fn only_child(node: Node<'_>) -> Option<Node<'_>> {
    code_children(node).into_iter().next()
}

/// Returns the named children of `node` that are code rather than comments
fn code_children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|child| !child.is_extra())
        .collect()
}

/// Returns the text of `node` in the probe `source`
fn text<'a>(source: &'a str, node: Node<'_>) -> &'a str {
    &source[node.byte_range()]
}

/// Returns the last segment of a path in the probe `source`, or [`None`]
/// when `path` is no path
///
/// [`None`]: std::option::Option::None
fn probe_last_segment<'a>(source: &'a str, path: Node<'_>) -> Option<&'a str> {
    match path.kind() {
        "identifier" => Some(text(source, path)),
        "scoped_identifier" => Some(text(source, path.child_by_field_name("name")?)),
        _ => None,
    }
}

/// Returns the last segment of a path, or [`None`] when `path` is no path
///
/// [`None`]: std::option::Option::None
fn last_segment<'a>(path: &DecoratedNode<'a>) -> Option<&'a str> {
    match path.kind() {
        "identifier" => Some(path.text()),
        "scoped_identifier" => path.child_by_field_name("name").map(|name| name.text()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::TargetKind;
    use stiles_testing::{assert_diagnostic, execute, parse};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// Runs the rule on `source` after `attach` adds what the provider
    /// knows of test code
    fn run_attaching(source: &str, attach: impl FnOnce(&mut DecoratedTree)) -> Vec<Diagnostic> {
        let mut tree = parse(source, Language::Rust);
        attach(&mut tree);
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(WeakAssertion::new()))];
        execute(&tree, &mut passes)
    }

    /// Returns the text of each finding in a test whose body is `body`
    fn flagged_in_test(body: &str) -> Vec<String> {
        let source = format!("#[test]\nfn t() {{\n    {body}\n}}\n");
        run_attaching(&source, |tree| test_decorations::mark(tree, "fn t"))
            .iter()
            .map(|diagnostic| {
                let span = diagnostic.span();
                source[span.start()..span.end()].to_owned()
            })
            .collect()
    }

    /// Returns the message of each finding in a test whose body is `body`
    fn messages_in_test(body: &str) -> Vec<String> {
        let source = format!("#[test]\nfn t() {{\n    {body}\n}}\n");
        run_attaching(&source, |tree| test_decorations::mark(tree, "fn t"))
            .iter()
            .map(|diagnostic| diagnostic.message().to_owned())
            .collect()
    }

    /// Runs the rule on a documented half, which the provider would mark
    /// as a test
    fn run_documented(source: &str) -> Vec<Diagnostic> {
        run_attaching(source, |tree| test_decorations::mark(tree, "fn "))
    }

    #[test]
    fn and_of_two_checks_is_not_flagged() {
        let flagged = flagged_in_test("assert!(a.is_ok() && b.is_ok());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn arithmetic_on_a_length_is_not_flagged() {
        let flagged = flagged_in_test("assert!(v.len() + 0);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assert_eq_of_a_whole_result_is_not_flagged() {
        let flagged = flagged_in_test("assert_eq!(result, Ok(()));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assert_eq_of_is_empty_with_false_is_flagged() {
        let flagged = flagged_in_test("assert_eq!(v.is_empty(), false);");

        assert_eq!(flagged, ["assert_eq!(v.is_empty(), false)"]);
    }

    #[test]
    fn assert_eq_of_is_ok_with_true_is_flagged() {
        let flagged = flagged_in_test("assert_eq!(x.is_ok(), true);");

        assert_eq!(flagged, ["assert_eq!(x.is_ok(), true)"]);
    }

    #[test]
    fn assert_eq_of_is_some_with_false_is_not_flagged() {
        let flagged = flagged_in_test("assert_eq!(x.is_some(), false);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assert_eq_of_length_with_zero_is_not_flagged() {
        let flagged = flagged_in_test("assert_eq!(v.len(), 0);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assert_eq_of_negation_with_false_is_flagged() {
        let flagged = flagged_in_test("assert_eq!(!x.is_some(), false);");

        assert_eq!(flagged, ["assert_eq!(!x.is_some(), false)"]);
    }

    #[test]
    fn assert_eq_of_two_values_is_not_flagged() {
        let flagged = flagged_in_test("assert_eq!(error, FindUserError::NotFound);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assert_eq_with_a_message_is_flagged() {
        let flagged = flagged_in_test("assert_eq!(x.is_ok(), true, \"parse {input}\");");

        assert_eq!(flagged, ["assert_eq!(x.is_ok(), true, \"parse {input}\")"]);
    }

    #[test]
    fn assert_eq_with_true_first_is_flagged() {
        let flagged = flagged_in_test("assert_eq!(true, x.is_some());");

        assert_eq!(flagged, ["assert_eq!(true, x.is_some())"]);
    }

    #[test]
    fn assert_ne_of_is_ok_with_false_is_flagged() {
        let flagged = flagged_in_test("assert_ne!(x.is_ok(), false);");

        assert_eq!(flagged, ["assert_ne!(x.is_ok(), false)"]);
    }

    #[test]
    fn assert_ne_of_is_some_with_true_is_not_flagged() {
        let flagged = flagged_in_test("assert_ne!(x.is_some(), true);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assert_ne_of_length_with_zero_is_flagged() {
        let flagged = flagged_in_test("assert_ne!(v.len(), 0);");

        assert_eq!(flagged, ["assert_ne!(v.len(), 0)"]);
    }

    #[test]
    fn assert_with_a_message_is_flagged() {
        let flagged = flagged_in_test("assert!(x.is_ok(), \"parse {input}: {x:?}\", input = 1);");

        assert_eq!(
            flagged,
            ["assert!(x.is_ok(), \"parse {input}: {x:?}\", input = 1)"]
        );
    }

    #[test]
    fn assertion_in_a_closure_in_a_test_is_flagged() {
        let flagged = flagged_in_test("items.iter().for_each(|item| assert!(item.is_some()));");

        assert_eq!(flagged, ["assert!(item.is_some())"]);
    }

    #[test]
    fn assertion_in_a_macro_argument_is_not_read() {
        let flagged = flagged_in_test("proptest! { fn p(x in 0..1) { assert!(x.is_ok()); } }");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn assertion_in_a_test_file_is_flagged() {
        let source = "fn helper() {\n    assert!(x.is_ok());\n}\n";

        let diagnostics = run_attaching(source, |tree| {
            test_decorations::target(tree, [TargetKind::IntegrationTest]);
        });

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn assertion_in_a_test_module_is_flagged() {
        let source = "#[cfg(test)]\nmod tests {\n    fn helper() {\n        \
                      assert!(x.is_ok());\n    }\n}\n";

        let diagnostics = run_attaching(source, |tree| test_decorations::mark(tree, "mod tests"));

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn assertion_in_braces_is_flagged() {
        let flagged = flagged_in_test("assert! { x.is_ok() };");

        assert_eq!(flagged, ["assert! { x.is_ok() }"]);
    }

    #[test]
    fn assertion_in_brackets_is_flagged() {
        let flagged = flagged_in_test("assert![x.is_ok()];");

        assert_eq!(flagged, ["assert![x.is_ok()]"]);
    }

    #[test]
    fn assertion_in_shipped_code_is_not_flagged() {
        let source = "fn check(x: Option<u8>) {\n    debug_assert!(x.is_some());\n}\n";

        let diagnostics = run_attaching(source, |tree| {
            test_decorations::target(tree, [TargetKind::Library]);
        });

        assert_eq!(diagnostics.len(), 0);
    }

    #[test]
    fn assertion_without_test_decorations_is_not_flagged() {
        let source = "#[test]\nfn t() {\n    assert!(x.is_ok());\n}\n";

        let diagnostics = run_attaching(source, |_| {});

        assert_eq!(diagnostics.len(), 0);
    }

    #[test]
    fn comment_in_the_arguments_is_skipped() {
        let flagged = flagged_in_test("assert!(/* parsed */ x.is_ok());");

        assert_eq!(flagged, ["assert!(/* parsed */ x.is_ok())"]);
    }

    #[test]
    fn comparison_with_a_variable_is_not_flagged() {
        let flagged = flagged_in_test("assert_eq!(x.is_ok(), expected);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn comparison_with_true_is_flagged() {
        let flagged = flagged_in_test("assert!(x.is_err() == true);");

        assert_eq!(flagged, ["assert!(x.is_err() == true)"]);
    }

    #[test]
    fn debug_assert_eq_in_a_test_is_flagged() {
        let flagged = flagged_in_test("debug_assert_eq!(x.is_some(), true);");

        assert_eq!(flagged, ["debug_assert_eq!(x.is_some(), true)"]);
    }

    #[test]
    fn debug_assert_in_a_test_is_flagged() {
        let flagged = flagged_in_test("debug_assert!(x.is_some());");

        assert_eq!(flagged, ["debug_assert!(x.is_some())"]);
    }

    #[test]
    fn debug_assert_ne_in_a_test_is_flagged() {
        let flagged = flagged_in_test("debug_assert_ne!(v.len(), 0);");

        assert_eq!(flagged, ["debug_assert_ne!(v.len(), 0)"]);
    }

    #[test]
    fn diagnostic_carries_the_rule_and_the_severity() {
        let source = "#[test]\nfn t() {\n    assert!(x.is_ok());\n}\n";

        let diagnostics = run_attaching(source, |tree| test_decorations::mark(tree, "fn t"));

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.weak-assertion")
            .has_severity(Severity::Error);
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
    fn empty_assertion_is_not_flagged() {
        let flagged = flagged_in_test("assert!();");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn free_function_is_not_flagged() {
        let flagged = flagged_in_test("assert!(is_ok(x));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn is_empty_is_not_flagged() {
        let flagged = flagged_in_test("assert!(v.is_empty());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn is_err_is_flagged() {
        let flagged = flagged_in_test("assert!(result.is_err());");

        assert_eq!(flagged, ["assert!(result.is_err())"]);
    }

    #[test]
    fn is_none_is_not_flagged() {
        let flagged = flagged_in_test("assert!(x.is_none());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn is_ok_is_flagged() {
        let flagged = flagged_in_test("assert!(result.is_ok());");

        assert_eq!(flagged, ["assert!(result.is_ok())"]);
    }

    #[test]
    fn is_some_is_flagged() {
        let flagged = flagged_in_test("assert!(x.is_some());");

        assert_eq!(flagged, ["assert!(x.is_some())"]);
    }

    #[test]
    fn length_at_least_one_is_flagged() {
        let flagged = flagged_in_test("assert!(v.len() >= 1);");

        assert_eq!(flagged, ["assert!(v.len() >= 1)"]);
    }

    #[test]
    fn length_at_most_zero_is_not_flagged() {
        let flagged = flagged_in_test("assert!(v.len() <= 0);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn length_below_one_is_not_flagged() {
        let flagged = flagged_in_test("assert!(v.len() < 1);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn length_greater_than_one_is_not_flagged() {
        let flagged = flagged_in_test("assert!(v.len() > 1);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn length_greater_than_zero_is_flagged() {
        let flagged = flagged_in_test("assert!(v.len() > 0);");

        assert_eq!(flagged, ["assert!(v.len() > 0)"]);
    }

    #[test]
    fn length_not_zero_is_flagged() {
        let flagged = flagged_in_test("assert!(v.len() != 0);");

        assert_eq!(flagged, ["assert!(v.len() != 0)"]);
    }

    #[test]
    fn length_of_zero_is_not_flagged() {
        let flagged = flagged_in_test("assert!(v.len() == 0);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn length_with_a_suffixed_literal_is_not_flagged() {
        let flagged = flagged_in_test("assert!(v.len() > 0usize);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn length_with_an_argument_is_not_flagged() {
        let flagged = flagged_in_test("assert!(v.len(unit) > 0);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn matches_in_brackets_is_flagged() {
        let flagged = flagged_in_test("assert!(matches![x, Some(_)]);");

        assert_eq!(flagged, ["assert!(matches![x, Some(_)])"]);
    }

    #[test]
    fn matches_with_a_guard_is_not_flagged() {
        let flagged = flagged_in_test("assert!(matches!(x, Some(_) if ready));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn matches_with_a_variant_that_compares_is_not_flagged() {
        let flagged = flagged_in_test("assert!(matches!(x, Err(FindUserError::NotFound)));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn matches_with_another_unit_pattern_is_not_flagged() {
        let flagged = flagged_in_test("assert!(!matches!(x, Ready));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn matches_with_another_variant_is_not_flagged() {
        let flagged = flagged_in_test("assert!(matches!(x, Ready(_)));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn matches_with_err_passes_for_any_error() {
        let messages = messages_in_test("assert!(matches!(x, Err(..)));");

        assert_eq!(messages, [AcceptsAny::Error.message()]);
    }

    #[test]
    fn matches_with_none_is_not_flagged() {
        let flagged = flagged_in_test("assert!(matches!(x, None));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn matches_with_ok_passes_for_any_ok_value() {
        let messages = messages_in_test("assert!(matches!(x, Ok(_)));");

        assert_eq!(messages, [AcceptsAny::OkValue.message()]);
    }

    #[test]
    fn matches_with_some_and_a_trailing_comma_is_flagged() {
        let flagged = flagged_in_test("assert!(matches!(x, Some( _ ),));");

        assert_eq!(flagged, ["assert!(matches!(x, Some( _ ),))"]);
    }

    #[test]
    fn matches_with_two_patterns_is_not_flagged() {
        let flagged = flagged_in_test("assert!(matches!(x, Ok(_) | Err(_)));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn matches_without_a_comma_is_not_flagged() {
        let flagged = flagged_in_test("assert!(matches!(Some(_)));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn message_for_any_contents_names_assert_eq() {
        let messages = messages_in_test("assert!(!v.is_empty());");

        assert_eq!(
            messages,
            [
                "this assertion passes for any contents; take the value in the Act step and \
                 compare it whole with `assert_eq!`"
            ]
        );
    }

    #[test]
    fn message_for_any_error_names_expect_err() {
        let messages = messages_in_test("assert!(x.is_err());");

        assert_eq!(
            messages,
            [
                "this assertion passes for any error; take the error in the Act step with \
                 `.expect_err()`, and compare it whole with `assert_eq!` when it carries data"
            ]
        );
    }

    #[test]
    fn message_for_any_ok_value_names_expect() {
        let messages = messages_in_test("assert!(x.is_ok());");

        assert_eq!(
            messages,
            [
                "this assertion passes for any value inside the `Ok`; take the value in the Act \
                 step with `.expect()`, and compare it whole with `assert_eq!` when it carries \
                 data"
            ]
        );
    }

    #[test]
    fn message_for_any_some_value_names_expect() {
        let messages = messages_in_test("assert!(x.is_some());");

        assert_eq!(
            messages,
            [
                "this assertion passes for any value inside the `Some`; take the value in the \
                 Act step with `.expect()`, and compare it whole with `assert_eq!` when it \
                 carries data"
            ]
        );
    }

    #[test]
    fn method_with_an_argument_is_not_flagged() {
        let flagged = flagged_in_test("assert!(x.is_ok(strict));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn mirrored_length_at_least_one_is_flagged() {
        let flagged = flagged_in_test("assert!(1 <= v.len());");

        assert_eq!(flagged, ["assert!(1 <= v.len())"]);
    }

    #[test]
    fn mirrored_length_at_most_one_is_not_flagged() {
        let flagged = flagged_in_test("assert!(1 >= v.len());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn mirrored_length_at_most_zero_is_not_flagged() {
        let flagged = flagged_in_test("assert!(0 >= v.len());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn mirrored_length_below_one_is_not_flagged() {
        let flagged = flagged_in_test("assert!(1 > v.len());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn mirrored_length_below_zero_is_not_flagged() {
        let flagged = flagged_in_test("assert!(0 > v.len());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn mirrored_length_greater_than_zero_is_flagged() {
        let flagged = flagged_in_test("assert!(0 < v.len());");

        assert_eq!(flagged, ["assert!(0 < v.len())"]);
    }

    #[test]
    fn mirrored_length_not_zero_is_flagged() {
        let flagged = flagged_in_test("assert!(0 != v.len());");

        assert_eq!(flagged, ["assert!(0 != v.len())"]);
    }

    #[test]
    fn mirrored_length_of_zero_is_not_flagged() {
        let flagged = flagged_in_test("assert!(0 == v.len());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn negated_is_empty_is_flagged() {
        let flagged = flagged_in_test("assert!(!v.is_empty());");

        assert_eq!(flagged, ["assert!(!v.is_empty())"]);
    }

    #[test]
    fn negated_is_err_passes_for_any_ok_value() {
        let messages = messages_in_test("assert!(!x.is_err());");

        assert_eq!(messages, [AcceptsAny::OkValue.message()]);
    }

    #[test]
    fn negated_is_none_passes_for_any_some_value() {
        let messages = messages_in_test("assert!(!x.is_none());");

        assert_eq!(messages, [AcceptsAny::SomeValue.message()]);
    }

    #[test]
    fn negated_is_ok_passes_for_any_error() {
        let messages = messages_in_test("assert!(!x.is_ok());");

        assert_eq!(messages, [AcceptsAny::Error.message()]);
    }

    #[test]
    fn negated_is_some_is_not_flagged() {
        let flagged = flagged_in_test("assert!(!(x.is_some()));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn negated_length_at_most_zero_is_flagged() {
        let flagged = flagged_in_test("assert!(!(v.len() <= 0));");

        assert_eq!(flagged, ["assert!(!(v.len() <= 0))"]);
    }

    #[test]
    fn negated_length_below_one_is_flagged() {
        let flagged = flagged_in_test("assert!(!(v.len() < 1));");

        assert_eq!(flagged, ["assert!(!(v.len() < 1))"]);
    }

    #[test]
    fn negated_length_of_zero_is_flagged() {
        let flagged = flagged_in_test("assert!(!(v.len() == 0));");

        assert_eq!(flagged, ["assert!(!(v.len() == 0))"]);
    }

    #[test]
    fn negated_matches_with_none_is_flagged() {
        let flagged = flagged_in_test("assert!(!matches!(x, None));");

        assert_eq!(flagged, ["assert!(!matches!(x, None))"]);
    }

    #[test]
    fn ordering_with_a_boolean_is_not_flagged() {
        let flagged = flagged_in_test("assert!(x.is_ok() > false);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn other_macro_in_the_condition_is_not_flagged() {
        let flagged = flagged_in_test("assert!(check!(x, Ok(_)));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn other_macro_is_not_flagged() {
        let flagged = flagged_in_test("ensure!(x.is_ok());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn other_method_is_not_flagged() {
        let flagged = flagged_in_test("assert!(x.is_valid());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn plain_flag_is_not_flagged() {
        let flagged = flagged_in_test("assert!(ready);");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn qualified_assert_is_flagged() {
        let flagged = flagged_in_test("std::assert!(x.is_ok());");

        assert_eq!(flagged, ["std::assert!(x.is_ok())"]);
    }

    #[test]
    fn qualified_matches_is_flagged() {
        let flagged = flagged_in_test("assert!(std::matches!(x, Ok(_)));");

        assert_eq!(flagged, ["assert!(std::matches!(x, Ok(_)))"]);
    }

    #[test]
    fn trait_auto_accepts_any() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<AcceptsAny>();
    }

    #[test]
    fn trait_auto_check() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<Check>();
    }

    #[test]
    fn trait_auto_comparison() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<Comparison>();
    }

    #[test]
    fn trait_auto_form() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<Form>();
    }

    #[test]
    fn trait_auto_truth() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<Truth>();
    }

    #[test]
    fn trait_auto_weak_assertion() {
        fn assert_auto<T: Send + Sync + Unpin>() {}
        assert_auto::<WeakAssertion>();
    }

    #[test]
    fn unary_other_than_not_is_not_read() {
        let flagged = flagged_in_test("assert!(*x.is_ok());");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn unparsable_arguments_are_not_flagged() {
        let flagged = flagged_in_test("assert!(x.is_ok() =>);");

        assert_eq!(flagged, Vec::<String>::new());
    }
}
