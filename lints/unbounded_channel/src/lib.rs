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
/// assert_eq!(unbounded_channel::RULE_ID.as_str(), "lint.unbounded-channel");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.unbounded-channel");

/// Flags a call that makes a channel without a bound
///
/// An unbounded channel turns a slow consumer into memory that grows
/// without limit, and the producer never learns that it should slow down.
/// A bounded channel gives that signal as backpressure. Only the author
/// knows the load, so the rule does not choose the capacity.
///
/// The rule reports a call to one of these functions. Its message gives the
/// bounded channel of the same crate to use instead:
///
/// - `tokio::sync::mpsc::unbounded_channel`, in place of
///   `tokio::sync::mpsc::channel`
/// - `std::sync::mpsc::channel`, in place of `std::sync::mpsc::sync_channel`
/// - `crossbeam_channel::unbounded`, in place of `crossbeam_channel::bounded`
/// - `flume::unbounded`, in place of `flume::bounded`
/// - `async_channel::unbounded`, in place of `async_channel::bounded`
/// - `futures::channel::mpsc::unbounded`, in place of
///   `futures::channel::mpsc::channel`
///
/// A call counts when the `Resolution` decoration of the called name
/// identifies the definition of the function. Rust-analyzer resolves it, so
/// a `use`, a rename, and a re-export such as `crossbeam::channel` reach the
/// definition. A local function with the same name resolves to itself
/// instead, and a name without the decoration keeps the rule silent. The
/// definition sits in a private module in some crates, so its path is not
/// the public path, such as `tokio::sync::mpsc::unbounded::unbounded_channel`.
///
/// The rule checks test code too, because a test that needs a channel can
/// give it a bound as well. Code inside a macro argument or a macro body is
/// invisible to the rule. Tree-sitter does not parse it as code, and the
/// provider resolves no name in it.
///
/// # Examples
///
/// ```text
/// // DON'T
/// fn mailbox() -> (UnboundedSender<Job>, UnboundedReceiver<Job>) {
///     tokio::sync::mpsc::unbounded_channel()
/// }
///
/// // DO
/// fn mailbox() -> (Sender<Job>, Receiver<Job>) {
///     tokio::sync::mpsc::channel(MAILBOX_CAPACITY)
/// }
/// ```
///
/// The rule reads what each called name resolves to, which the Rust
/// provider attaches as decorations. This example attaches it by hand.
///
/// ```
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, Resolution, TypePath};
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
/// use unbounded_channel::UnboundedChannel;
///
/// let mut tree = parse("fn f() { flume::unbounded::<u8>(); }", Language::Rust);
/// let function = tree.root_node().named_child(0).unwrap();
/// let statement = function.child_by_field_name("body").unwrap().named_child(0).unwrap();
/// let call = statement.named_child(0).unwrap();
/// let generic = call.child_by_field_name("function").unwrap();
/// let name = generic.child_by_field_name("function").unwrap().id();
/// let unbounded = Resolution::builder()
///     .kind(DefinitionKind::Function)
///     .origin(DefinitionOrigin::OtherCrate)
///     .krate("flume")
///     .path(TypePath::builder().krate("flume").modules([] as [&str; 0]).name("unbounded").build())
///     .build();
/// tree.decorations_mut().insert(name, unbounded);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(UnboundedChannel));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct UnboundedChannel;

impl RustLintPass for UnboundedChannel {
    fn check_call_expression(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let called = match node.child_by_field_name("function") {
            Some(generic) if generic.kind() == "generic_function" => {
                generic.child_by_field_name("function")
            }
            function => function,
        };
        let Some(unbounded) = called
            .and_then(|name| name.decoration::<Resolution>())
            .and_then(|resolution| resolution.path())
            .and_then(|path| UNBOUNDED.iter().find(|known| *path == known.definition))
        else {
            return Vec::new();
        };

        vec![
            Diagnostic::builder()
                .rule_id(RULE_ID)
                .severity(Severity::Error)
                .message(format!(
                    "`{}` makes a channel without a bound; use `{}` with a capacity you choose, so that a slow consumer slows the producer down",
                    unbounded.public, unbounded.bounded
                ))
                .span(node.span())
                .build(),
        ]
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for UnboundedChannel {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<Resolution>()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [UnboundedChannel]];

/// A function that makes an unbounded channel, with the bounded one to use instead
struct Unbounded {
    /// The path of the definition, which `Resolution` gives
    ///
    /// A crate that moves the definition to another module needs a new
    /// entry, or the rule misses the calls of its new version.
    definition: TypePathRef<'static>,
    /// The public path that a caller writes
    public: &'static str,
    /// The public path of the bounded channel of the same crate
    bounded: &'static str,
}

/// Every function that the rule reports
const UNBOUNDED: [Unbounded; 6] = [
    Unbounded {
        definition: TypePathRef::builder()
            .krate("tokio")
            .modules(&["sync", "mpsc", "unbounded"])
            .name("unbounded_channel")
            .build(),
        public: "tokio::sync::mpsc::unbounded_channel",
        bounded: "tokio::sync::mpsc::channel",
    },
    Unbounded {
        definition: TypePathRef::builder()
            .krate("std")
            .modules(&["sync", "mpsc"])
            .name("channel")
            .build(),
        public: "std::sync::mpsc::channel",
        bounded: "std::sync::mpsc::sync_channel",
    },
    Unbounded {
        definition: TypePathRef::builder()
            .krate("crossbeam_channel")
            .modules(&["channel"])
            .name("unbounded")
            .build(),
        public: "crossbeam_channel::unbounded",
        bounded: "crossbeam_channel::bounded",
    },
    Unbounded {
        definition: TypePathRef::builder()
            .krate("flume")
            .modules(&[])
            .name("unbounded")
            .build(),
        public: "flume::unbounded",
        bounded: "flume::bounded",
    },
    Unbounded {
        definition: TypePathRef::builder()
            .krate("async_channel")
            .modules(&[])
            .name("unbounded")
            .build(),
        public: "async_channel::unbounded",
        bounded: "async_channel::bounded",
    },
    Unbounded {
        definition: TypePathRef::builder()
            .krate("futures_channel")
            .modules(&["mpsc"])
            .name("unbounded")
            .build(),
        public: "futures::channel::mpsc::unbounded",
        bounded: "futures::channel::mpsc::channel",
    },
];

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, TypePath};
    use stiles_testing::{assert_diagnostic, execute, parse_at};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// The path the tests give a file the rule checks
    const LIBRARY: &str = "/work/project/crates/worker/src/mailbox.rs";

    /// Returns what the provider attaches to a name of the function that `path` spells
    ///
    /// The path spells the crate, the modules, and the name of the
    /// definition, as `tokio::sync::mpsc::unbounded::unbounded_channel`.
    /// The crate `sample` is the checked one.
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
            .kind(DefinitionKind::Function)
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

    /// Returns the full public paths that every test resolves, each to its definition
    fn standard_names() -> Vec<(&'static str, Resolution)> {
        vec![
            (
                "tokio::sync::mpsc::unbounded_channel",
                function("tokio::sync::mpsc::unbounded::unbounded_channel"),
            ),
            (
                "tokio::sync::mpsc::channel",
                function("tokio::sync::mpsc::bounded::channel"),
            ),
            (
                "std::sync::mpsc::channel",
                function("std::sync::mpsc::channel"),
            ),
            (
                "std::sync::mpsc::sync_channel",
                function("std::sync::mpsc::sync_channel"),
            ),
            (
                "std::sync::oneshot::channel",
                function("std::sync::oneshot::channel"),
            ),
            (
                "crossbeam_channel::unbounded",
                function("crossbeam_channel::channel::unbounded"),
            ),
            (
                "crossbeam_channel::bounded",
                function("crossbeam_channel::channel::bounded"),
            ),
            ("flume::unbounded", function("flume::unbounded")),
            ("flume::bounded", function("flume::bounded")),
            (
                "async_channel::unbounded",
                function("async_channel::unbounded"),
            ),
            ("async_channel::bounded", function("async_channel::bounded")),
            (
                "futures::channel::mpsc::unbounded",
                function("futures_channel::mpsc::unbounded"),
            ),
            (
                "futures::channel::mpsc::channel",
                function("futures_channel::mpsc::channel"),
            ),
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
        if ["identifier", "scoped_identifier"].contains(&node.kind())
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
            vec![Box::new(RustLintPassAdapter::new(UnboundedChannel))];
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

    /// The finding text for a call of `tokio::sync::mpsc::unbounded_channel`
    const TOKIO_MESSAGE: &str = "`tokio::sync::mpsc::unbounded_channel` makes a channel without a bound; use `tokio::sync::mpsc::channel` with a capacity you choose, so that a slow consumer slows the producer down";

    /// The finding text for a call of `std::sync::mpsc::channel`
    const STD_MESSAGE: &str = "`std::sync::mpsc::channel` makes a channel without a bound; use `std::sync::mpsc::sync_channel` with a capacity you choose, so that a slow consumer slows the producer down";

    /// The finding text for a call of `crossbeam_channel::unbounded`
    const CROSSBEAM_MESSAGE: &str = "`crossbeam_channel::unbounded` makes a channel without a bound; use `crossbeam_channel::bounded` with a capacity you choose, so that a slow consumer slows the producer down";

    /// The finding text for a call of `flume::unbounded`
    const FLUME_MESSAGE: &str = "`flume::unbounded` makes a channel without a bound; use `flume::bounded` with a capacity you choose, so that a slow consumer slows the producer down";

    /// The finding text for a call of `async_channel::unbounded`
    const ASYNC_CHANNEL_MESSAGE: &str = "`async_channel::unbounded` makes a channel without a bound; use `async_channel::bounded` with a capacity you choose, so that a slow consumer slows the producer down";

    /// The finding text for a call of `futures::channel::mpsc::unbounded`
    const FUTURES_MESSAGE: &str = "`futures::channel::mpsc::unbounded` makes a channel without a bound; use `futures::channel::mpsc::channel` with a capacity you choose, so that a slow consumer slows the producer down";

    #[test]
    fn async_channel_unbounded_is_flagged() {
        let messages = messages("fn f() { let (tx, rx) = async_channel::unbounded(); }");

        assert_eq!(messages, vec![ASYNC_CHANNEL_MESSAGE]);
    }

    #[test]
    fn bounded_async_channel_is_not_flagged() {
        let messages = messages("fn f() { let (tx, rx) = async_channel::bounded(8); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn bounded_crossbeam_channel_is_not_flagged() {
        let messages = messages("fn f() { let (tx, rx) = crossbeam_channel::bounded(8); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn bounded_flume_channel_is_not_flagged() {
        let messages = messages("fn f() { let (tx, rx) = flume::bounded(8); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn bounded_futures_channel_is_not_flagged() {
        let messages = messages("fn f() { let (tx, rx) = futures::channel::mpsc::channel(8); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn bounded_tokio_channel_is_not_flagged() {
        let messages = messages("fn f() { let (tx, rx) = tokio::sync::mpsc::channel(8); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_in_a_test_function_is_flagged() {
        let source = "#[test]\nfn delivers() {\n    let (tx, rx) = flume::unbounded();\n}";

        let messages = messages(source);

        assert_eq!(messages, vec![FLUME_MESSAGE]);
    }

    #[test]
    fn call_inside_a_macro_is_not_flagged() {
        let messages = messages("fn f() { spawn!(flume::unbounded()); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_of_a_local_function_with_the_same_name_is_not_flagged() {
        let source = "fn unbounded_channel() -> Mailbox { Mailbox::default() }\nfn f() { let mailbox = unbounded_channel(); }";

        let messages = messages_resolving(
            source,
            &[("unbounded_channel", function("sample::unbounded_channel"))],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_through_a_re_export_is_flagged() {
        let messages = messages_resolving(
            "fn f() { let (tx, rx) = crossbeam::channel::unbounded(); }",
            &[(
                "crossbeam::channel::unbounded",
                function("crossbeam_channel::channel::unbounded"),
            )],
        );

        assert_eq!(messages, vec![CROSSBEAM_MESSAGE]);
    }

    #[test]
    fn call_with_a_turbofish_is_flagged() {
        let messages =
            messages("fn f() { let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Job>(); }");

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    #[test]
    fn call_without_a_resolution_is_not_flagged() {
        let tree = parse_at(
            LIBRARY,
            "fn f() { let (tx, rx) = tokio::sync::mpsc::unbounded_channel(); }",
            Language::Rust,
        );
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(UnboundedChannel))];

        let diagnostics = execute(&tree, &mut passes);

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn crossbeam_unbounded_after_a_use_is_flagged() {
        let source = "use crossbeam_channel::unbounded;\nfn f() { let (tx, rx) = unbounded(); }";

        let messages = messages_resolving(
            source,
            &[(
                "unbounded",
                function("crossbeam_channel::channel::unbounded"),
            )],
        );

        assert_eq!(messages, vec![CROSSBEAM_MESSAGE]);
    }

    #[test]
    fn crossbeam_unbounded_is_flagged() {
        let messages = messages("fn f() { let (tx, rx) = crossbeam_channel::unbounded(); }");

        assert_eq!(messages, vec![CROSSBEAM_MESSAGE]);
    }

    #[test]
    fn diagnostic_has_rule_id_severity_and_span() {
        let diagnostics =
            diagnostics_resolving("fn f() { let (tx, rx) = flume::unbounded(); }", &[]);

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.unbounded-channel")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 24..42);
    }

    #[test]
    fn diagnostic_is_reported_once_per_call() {
        let source =
            "fn f() {\n    let a = flume::unbounded();\n    let b = flume::unbounded();\n}";

        let diagnostics = diagnostics_resolving(source, &[]);

        assert_eq!(diagnostics.len(), 2);
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        let mut tree = stiles_testing::parse(source, Language::Rust);
        resolve(&mut tree, &standard_names());
        execute(
            &tree,
            &mut [Box::new(RustLintPassAdapter::new(UnboundedChannel))],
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
    fn flume_unbounded_after_a_use_is_flagged() {
        let source = "use flume::unbounded;\nfn f() { let (tx, rx) = unbounded(); }";

        let messages = messages_resolving(source, &[("unbounded", function("flume::unbounded"))]);

        assert_eq!(messages, vec![FLUME_MESSAGE]);
    }

    #[test]
    fn flume_unbounded_is_flagged() {
        let messages = messages("fn f() { let (tx, rx) = flume::unbounded(); }");

        assert_eq!(messages, vec![FLUME_MESSAGE]);
    }

    #[test]
    fn futures_unbounded_is_flagged() {
        let messages = messages("fn f() { let (tx, rx) = futures::channel::mpsc::unbounded(); }");

        assert_eq!(messages, vec![FUTURES_MESSAGE]);
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn reads_returns_the_resolution() {
        let reads = stiles_plugin::DeclaresRules::reads(&UnboundedChannel);

        assert_eq!(reads, stiles_plugin::Reads::of::<Resolution>());
    }

    #[test]
    fn std_channel_after_a_use_is_flagged() {
        let source = "use std::sync::mpsc;\nfn f() { let (tx, rx) = mpsc::channel(); }";

        let messages = messages_resolving(
            source,
            &[("mpsc::channel", function("std::sync::mpsc::channel"))],
        );

        assert_eq!(messages, vec![STD_MESSAGE]);
    }

    #[test]
    fn std_channel_is_flagged() {
        let messages = messages("fn f() { let (tx, rx) = std::sync::mpsc::channel(); }");

        assert_eq!(messages, vec![STD_MESSAGE]);
    }

    #[test]
    fn std_oneshot_channel_is_not_flagged() {
        let messages = messages("fn f() { let (tx, rx) = std::sync::oneshot::channel(); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn std_sync_channel_is_not_flagged() {
        let messages = messages("fn f() { let (tx, rx) = std::sync::mpsc::sync_channel(8); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn tokio_unbounded_channel_after_a_renaming_use_is_flagged() {
        let source = "use tokio::sync::mpsc::unbounded_channel as mailbox;\nfn f() { let (tx, rx) = mailbox(); }";

        let messages = messages_resolving(
            source,
            &[(
                "mailbox",
                function("tokio::sync::mpsc::unbounded::unbounded_channel"),
            )],
        );

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    #[test]
    fn tokio_unbounded_channel_after_a_use_is_flagged() {
        let source = "use tokio::sync::mpsc::unbounded_channel;\nfn f() { let (tx, rx) = unbounded_channel(); }";

        let messages = messages_resolving(
            source,
            &[(
                "unbounded_channel",
                function("tokio::sync::mpsc::unbounded::unbounded_channel"),
            )],
        );

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    #[test]
    fn tokio_unbounded_channel_is_flagged() {
        let messages =
            messages("fn f() { let (tx, rx) = tokio::sync::mpsc::unbounded_channel(); }");

        assert_eq!(messages, vec![TOKIO_MESSAGE]);
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<UnboundedChannel>();
    }

    #[test]
    fn trait_send_unbounded() {
        fn assert_send<T: Send>() {}
        assert_send::<Unbounded>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<UnboundedChannel>();
    }

    #[test]
    fn trait_sync_unbounded() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<Unbounded>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<UnboundedChannel>();
    }

    #[test]
    fn trait_unpin_unbounded() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<Unbounded>();
    }
}
