use stiles_rust::decorations::{DefinitionKind, Resolution};
use stiles_rust::{RuleId, RustLintPass};
use stiles_types::{DecoratedNode, Diagnostic, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(select_macro::RULE_ID.as_str(), "lint.select-macro");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.select-macro");

/// Flags a call of a `select!` macro that races futures
///
/// A `select!` drops each future that it owns and that loses the race, at
/// its current `.await`. A future that was halfway through a read, a write,
/// or a send then loses its work. A future that the macro borrows can outlive the
/// race. It then stops being polled, and a lock that it holds deadlocks
/// the task. Three designs avoid these bugs:
///
/// - an owned race combinator when exactly one operation should finish first
/// - merged streams for a continuous sequence of events
/// - an actor for a stateful event loop
///
/// The rule reports a call of `tokio::select!`, `futures::select!`, or
/// `futures::select_biased!`. A call counts when the `Resolution`
/// decoration of the macro name gives the crate and the name of one of
/// these macros. `#[macro_export]` places an exported macro at the root of
/// its crate, so the module that defines it is not part of its public path.
/// A `use`, a rename, and a re-export such as `futures::select` reach the
/// definition. A macro of another crate with the same name resolves to that
/// crate, as `crossbeam_channel::select!` does. A name without the
/// decoration keeps the rule silent.
///
/// The rule checks test code too, because a test can race its futures
/// without `select!` as well. A `select!` inside the arguments of another
/// macro is invisible to the rule. Tree-sitter does not parse it as code,
/// and the provider resolves no name in it.
///
/// # Examples
///
/// ```text
/// // DON'T
/// async fn next_event(jobs: &mut Receiver<Job>, shutdown: &CancellationToken) -> Event {
///     tokio::select! {
///         Some(job) = jobs.recv() => Event::Job(job),
///         () = shutdown.cancelled() => Event::Shutdown,
///     }
/// }
///
/// // DO
/// fn events(jobs: Receiver<Job>, shutdown: CancellationToken) -> impl Stream<Item = Event> {
///     let jobs = ReceiverStream::new(jobs).map(Event::Job);
///     let shutdown = stream::once(shutdown.cancelled_owned()).map(|()| Event::Shutdown);
///     stream::select(jobs, shutdown)
/// }
/// ```
///
/// The rule reads what each macro name resolves to, which the Rust provider
/// attaches as decorations. This example attaches it by hand.
///
/// ```
/// use select_macro::SelectMacro;
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, Resolution, TypePath};
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
///
/// let mut tree = parse("async fn f() { tokio::select! { _ = a() => {} } }", Language::Rust);
/// let function = tree.root_node().named_child(0).unwrap();
/// let call = function.child_by_field_name("body").unwrap().named_child(0).unwrap();
/// let name = call.child_by_field_name("macro").unwrap().id();
/// let select = Resolution::builder()
///     .kind(DefinitionKind::Macro)
///     .origin(DefinitionOrigin::OtherCrate)
///     .krate("tokio")
///     .path(TypePath::builder().krate("tokio").modules(["macros", "select"]).name("select").build())
///     .build();
/// tree.decorations_mut().insert(name, select);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(SelectMacro));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct SelectMacro;

impl RustLintPass for SelectMacro {
    fn check_macro_invocation(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let Some(select) = node
            .child_by_field_name("macro")
            .and_then(|name| name.decoration::<Resolution>())
            .and_then(|resolution| SELECTS.iter().find(|known| known.is(resolution)))
        else {
            return Vec::new();
        };

        vec![
            Diagnostic::builder()
                .rule_id(RULE_ID)
                .severity(Severity::Error)
                .message(format!(
                    "`{}` cancels each branch that loses the race, or leaves a borrowed one unpolled; use an owned race combinator when one operation should finish first, merged streams for a sequence of events, or an actor for a stateful event loop",
                    select.public
                ))
                .span(node.span())
                .build(),
        ]
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for SelectMacro {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<Resolution>()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [SelectMacro]];

/// A `select!` macro that the rule reports
struct Select {
    /// The crate that defines the macro
    krate: &'static str,
    /// The name of the macro
    name: &'static str,
    /// The public path that a caller writes
    public: &'static str,
}

impl Select {
    /// Returns whether `resolution` identifies this macro
    fn is(&self, resolution: &Resolution) -> bool {
        resolution.kind() == DefinitionKind::Macro
            && resolution
                .path()
                .is_some_and(|path| path.krate() == self.krate && path.name() == self.name)
    }
}

/// Every macro that the rule reports
///
/// `futures` re-exports the macros of `futures_util`, so the definitions
/// sit there.
const SELECTS: [Select; 3] = [
    Select {
        krate: "tokio",
        name: "select",
        public: "tokio::select!",
    },
    Select {
        krate: "futures_util",
        name: "select",
        public: "futures::select!",
    },
    Select {
        krate: "futures_util",
        name: "select_biased",
        public: "futures::select_biased!",
    },
];

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::{DefinitionOrigin, TypePath};
    use stiles_testing::{assert_diagnostic, execute, parse_at};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// The path the tests give a file the rule checks
    const LIBRARY: &str = "/work/project/crates/worker/src/events.rs";

    /// Returns what the provider attaches to a name of the item that `path` spells
    ///
    /// The path spells the crate, the modules, and the name of the
    /// definition, as `tokio::macros::select::select`. The crate `sample` is
    /// the checked one.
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

    /// Returns what the provider attaches to a name of the macro that `path` spells
    fn macro_at(path: &str) -> Resolution {
        defined(DefinitionKind::Macro, path)
    }

    /// Returns the full public paths that every test resolves, each to its definition
    fn standard_names() -> Vec<(&'static str, Resolution)> {
        vec![
            ("tokio::select", macro_at("tokio::macros::select::select")),
            ("tokio::join", macro_at("tokio::macros::join::join")),
            (
                "futures::select",
                macro_at("futures_util::async_await::select_mod::select"),
            ),
            (
                "futures::select_biased",
                macro_at("futures_util::async_await::select_mod::select_biased"),
            ),
            (
                "futures::stream_select",
                macro_at("futures_util::async_await::stream_select_mod::stream_select"),
            ),
            (
                "crossbeam_channel::select",
                macro_at("crossbeam_channel::select_macro::select"),
            ),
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
            vec![Box::new(RustLintPassAdapter::new(SelectMacro))];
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

    /// The finding text for a call of `tokio::select!`
    const TOKIO_MESSAGE: &str = "`tokio::select!` cancels each branch that loses the race, or leaves a borrowed one unpolled; use an owned race combinator when one operation should finish first, merged streams for a sequence of events, or an actor for a stateful event loop";

    /// The finding text for a call of `futures::select!`
    const FUTURES_MESSAGE: &str = "`futures::select!` cancels each branch that loses the race, or leaves a borrowed one unpolled; use an owned race combinator when one operation should finish first, merged streams for a sequence of events, or an actor for a stateful event loop";

    /// The finding text for a call of `futures::select_biased!`
    const FUTURES_BIASED_MESSAGE: &str = "`futures::select_biased!` cancels each branch that loses the race, or leaves a borrowed one unpolled; use an owned race combinator when one operation should finish first, merged streams for a sequence of events, or an actor for a stateful event loop";

    /// A body of a `select!` that every test uses
    const BRANCHES: &str = "{ job = jobs.recv() => handle(job), _ = stop() => {} }";

    #[test]
    fn bare_select_without_a_resolution_is_not_flagged() {
        let messages = messages(&format!("async fn f() {{ select! {BRANCHES} }}"));

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_test_function_is_flagged() {
        let source =
            format!("#[tokio::test]\nasync fn races() {{\n    tokio::select! {BRANCHES}\n}}");

        let messages = messages(&source);

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    /// Pins that tree-sitter makes no macro call inside the arguments of
    /// another macro, so the rule never sees one there
    #[test]
    fn call_inside_another_macro_is_not_flagged() {
        let messages = messages(&format!(
            "async fn f() {{ spawn!(async {{ tokio::select! {BRANCHES} }}); }}"
        ));

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn crossbeam_select_after_a_use_is_not_flagged() {
        let source = "use crossbeam_channel::select;\nfn f() { select! { recv(jobs) -> job => handle(job) } }";

        let messages = messages_resolving(
            source,
            &[(
                "select",
                macro_at("crossbeam_channel::select_macro::select"),
            )],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn crossbeam_select_is_not_flagged() {
        let messages =
            messages("fn f() { crossbeam_channel::select! { recv(jobs) -> job => handle(job) } }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn diagnostic_has_rule_id_severity_and_span() {
        let diagnostics =
            diagnostics_resolving("async fn f() { tokio::select! { _ = a() => {} } }", &[]);

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.select-macro")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 15..47);
    }

    #[test]
    fn diagnostic_is_reported_once_per_call() {
        let source = format!(
            "async fn f() {{\n    tokio::select! {BRANCHES}\n    tokio::select! {BRANCHES}\n}}"
        );

        let diagnostics = diagnostics_resolving(&source, &[]);

        assert_eq!(diagnostics.len(), 2);
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        let mut tree = stiles_testing::parse(source, Language::Rust);
        resolve(&mut tree, &standard_names());
        execute(
            &tree,
            &mut [Box::new(RustLintPassAdapter::new(SelectMacro))],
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

    #[test]
    fn function_of_a_select_crate_is_not_flagged() {
        let messages = messages_resolving(
            "async fn f() { tokio::select! { _ = a() => {} } }",
            &[(
                "tokio::select",
                defined(DefinitionKind::Function, "tokio::macros::select::select"),
            )],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn futures_select_after_a_use_is_flagged() {
        let source = format!("use futures::select;\nasync fn f() {{ select! {BRANCHES} }}");

        let messages = messages_resolving(
            &source,
            &[(
                "select",
                macro_at("futures_util::async_await::select_mod::select"),
            )],
        );

        assert_eq!(messages, vec![FUTURES_MESSAGE]);
    }

    #[test]
    fn futures_select_biased_after_a_use_is_flagged() {
        let source =
            format!("use futures::select_biased;\nasync fn f() {{ select_biased! {BRANCHES} }}");

        let messages = messages_resolving(
            &source,
            &[(
                "select_biased",
                macro_at("futures_util::async_await::select_mod::select_biased"),
            )],
        );

        assert_eq!(messages, vec![FUTURES_BIASED_MESSAGE]);
    }

    #[test]
    fn futures_select_biased_is_flagged() {
        let messages = messages(&format!(
            "async fn f() {{ futures::select_biased! {BRANCHES} }}"
        ));

        assert_eq!(messages, vec![FUTURES_BIASED_MESSAGE]);
    }

    #[test]
    fn futures_select_is_flagged() {
        let messages = messages(&format!("async fn f() {{ futures::select! {BRANCHES} }}"));

        assert_eq!(messages, vec![FUTURES_MESSAGE]);
    }

    #[test]
    fn futures_stream_select_is_not_flagged() {
        let messages = messages("fn f() { let events = futures::stream_select!(jobs, stops); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn local_macro_named_select_is_not_flagged() {
        let source = format!(
            "macro_rules! select {{ ($($t:tt)*) => {{}} }}\nasync fn f() {{ select! {BRANCHES} }}"
        );

        let messages = messages_resolving(&source, &[("select", macro_at("sample::select"))]);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn reads_returns_the_resolution() {
        let reads = stiles_plugin::DeclaresRules::reads(&SelectMacro);

        assert_eq!(reads, stiles_plugin::Reads::of::<Resolution>());
    }

    #[test]
    fn select_of_a_crate_that_defines_no_select_macro_is_not_flagged() {
        let messages = messages_resolving(
            "async fn f() { worker::select! { _ = a() => {} } }",
            &[("worker::select", macro_at("worker::select"))],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn tokio_join_is_not_flagged() {
        let messages = messages("async fn f() { let (a, b) = tokio::join!(first(), second()); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn tokio_select_after_a_renaming_use_is_flagged() {
        let source = format!("use tokio::select as race;\nasync fn f() {{ race! {BRANCHES} }}");

        let messages = messages_resolving(
            &source,
            &[("race", macro_at("tokio::macros::select::select"))],
        );

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    #[test]
    fn tokio_select_after_a_use_is_flagged() {
        let source = format!("use tokio::select;\nasync fn f() {{ select! {BRANCHES} }}");

        let messages = messages_resolving(
            &source,
            &[("select", macro_at("tokio::macros::select::select"))],
        );

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    #[test]
    fn tokio_select_biased_is_flagged() {
        let messages = messages(
            "async fn f() { tokio::select! { biased; job = jobs.recv() => handle(job), _ = stop() => {} } }",
        );

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    #[test]
    fn tokio_select_is_flagged() {
        let messages = messages(&format!("async fn f() {{ tokio::select! {BRANCHES} }}"));

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<SelectMacro>();
    }

    #[test]
    fn trait_send_select() {
        fn assert_send<T: Send>() {}
        assert_send::<Select>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<SelectMacro>();
    }

    #[test]
    fn trait_sync_select() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<Select>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<SelectMacro>();
    }

    #[test]
    fn trait_unpin_select() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<Select>();
    }
}
