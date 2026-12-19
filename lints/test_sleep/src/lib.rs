#[cfg(feature = "plugin")]
use stiles_rust::ReadsTestCode as _;
use stiles_rust::decorations::{Resolution, TypePathRef};
use stiles_rust::{RuleId, RustLintPass, is_test_code};
use stiles_types::{DecoratedNode, Diagnostic, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(test_sleep::RULE_ID.as_str(), "lint.test-sleep");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.test-sleep");

/// Flags a fixed sleep in a test
///
/// A test that sleeps for a fixed time guesses how long the event that it
/// waits for takes. On a loaded machine the guess is too short, and the
/// test fails on some runs only. On a fast machine the guess is too long,
/// and the test wastes the time. A test waits for the event itself instead,
/// with a timeout that only a failure reaches. The event can be a message
/// on a channel, a `JoinHandle`, or a readiness future. A Tokio test can
/// also pause its clock. Then a sleep advances a virtual clock and costs no
/// time.
///
/// The rule reports a call to one of these functions in test code:
///
/// - `std::thread::sleep`
/// - `tokio::time::sleep`
/// - `tokio::time::sleep_until`
///
/// The rule skips a Tokio sleep in a function whose `test` attribute holds
/// `start_paused = true`, such as `#[tokio::test(start_paused = true)]`.
/// The Tokio clock of that test starts paused. A call of
/// `tokio::time::pause()` in the body does not count. Such a test pauses
/// its clock with the attribute instead. A paused Tokio clock does not stop
/// `std::thread::sleep`, which blocks the thread for real time, so the rule
/// reports it in such a test too.
///
/// A function counts when the `Resolution` decoration of its called name
/// identifies its definition. Rust-analyzer resolves it, so a `use` and a
/// rename reach the definition. A local function with the same name
/// resolves to itself instead, and a name without the decoration keeps the
/// rule silent. Code inside a macro argument or a macro body is invisible
/// to the rule. Tree-sitter does not parse it as code, and the provider
/// resolves no name in it.
///
/// The rule reads only test code, which the Rust provider marks with the
/// `TestCode` decoration, such as a test function or a `cfg(test)` module.
/// A file is test code too when its kinds are only integration tests and
/// benches. A program that ships may sleep on purpose, such as between
/// retries.
///
/// # Examples
///
/// ```text
/// // DON'T
/// #[test]
/// fn get_with_started_server_returns_ok() {
///     let server = Server::start(listener, config);
///     thread::sleep(Duration::from_millis(500));
///
///     let response = get(server.address());
///
///     assert_eq!(response.status(), 200);
/// }
///
/// // DO
/// #[test]
/// fn get_with_started_server_returns_ok() {
///     let server = Server::start(listener, config);
///     server.ready().recv_timeout(Duration::from_secs(5)).unwrap();
///
///     let response = get(server.address());
///
///     assert_eq!(response.status(), 200);
/// }
/// ```
///
/// The rule reads what each called name resolves to and which code is test
/// code, which the Rust provider attaches as decorations. This example
/// attaches them by hand.
///
/// ```
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::{
///     DefinitionKind, DefinitionOrigin, Resolution, TestCode, TypePath,
/// };
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
/// use test_sleep::TestSleep;
///
/// let mut tree = parse("fn t() { std::thread::sleep(delay); }", Language::Rust);
/// let function = tree.root_node().named_child(0).unwrap();
/// let statement = function.child_by_field_name("body").unwrap().named_child(0).unwrap();
/// let call = statement.named_child(0).unwrap();
/// let name = call.child_by_field_name("function").unwrap().id();
/// let function = function.id();
/// let sleep = Resolution::builder()
///     .kind(DefinitionKind::Function)
///     .origin(DefinitionOrigin::OtherCrate)
///     .krate("std")
///     .path(TypePath::builder().krate("std").modules(["thread", "functions"]).name("sleep").build())
///     .build();
/// tree.decorations_mut().insert(name, sleep);
/// tree.decorations_mut().insert(function, TestCode::Marked);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(TestSleep));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct TestSleep;

impl RustLintPass for TestSleep {
    fn check_call_expression(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let Some(sleep) = node
            .child_by_field_name("function")
            .and_then(|name| name.decoration::<Resolution>())
            .and_then(|resolution| resolution.path())
            .and_then(|path| SLEEPS.iter().find(|known| *path == known.definition))
        else {
            return Vec::new();
        };
        let message = match sleep.clock {
            Clock::Thread => THREAD_MESSAGE,
            Clock::Tokio if in_paused_test(node) => return Vec::new(),
            Clock::Tokio => TOKIO_MESSAGE,
        };
        if !is_test_code(node) {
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
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for TestSleep {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<Resolution>().and_test_code()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [TestSleep]];

/// The text of a finding on `std::thread::sleep`, which states the
/// convention and its fix
const THREAD_MESSAGE: &str = "a test waits for the event, not for a fixed time: wait on a \
                              channel, a `JoinHandle`, or a readiness future with a timeout";

/// The text of a finding on a Tokio sleep, which also offers the paused clock
const TOKIO_MESSAGE: &str = "a test waits for the event, not for a fixed time: wait on a channel, \
                             a `JoinHandle`, or a readiness future with a timeout, or pause the \
                             Tokio clock with `#[tokio::test(start_paused = true)]`";

/// The clock that a sleep waits on
enum Clock {
    /// The clock of the system, which a sleep waits on for real time
    Thread,
    /// The clock of Tokio, which a test can pause
    Tokio,
}

/// A function that sleeps for a fixed time, with the clock it waits on
struct Sleep {
    /// The path of the definition, which `Resolution` gives
    ///
    /// A crate that moves the definition to another module needs a new
    /// entry, or the rule misses the calls of its new version.
    definition: TypePathRef<'static>,
    /// The clock that the sleep waits on
    clock: Clock,
}

/// Every function that the rule reports
///
/// Rust 1.93 moved `std::thread::sleep` into the private module
/// `functions`, so both places are here.
const SLEEPS: [Sleep; 4] = [
    Sleep {
        definition: TypePathRef::builder()
            .krate("std")
            .modules(&["thread"])
            .name("sleep")
            .build(),
        clock: Clock::Thread,
    },
    Sleep {
        definition: TypePathRef::builder()
            .krate("std")
            .modules(&["thread", "functions"])
            .name("sleep")
            .build(),
        clock: Clock::Thread,
    },
    Sleep {
        definition: TypePathRef::builder()
            .krate("tokio")
            .modules(&["time", "sleep"])
            .name("sleep")
            .build(),
        clock: Clock::Tokio,
    },
    Sleep {
        definition: TypePathRef::builder()
            .krate("tokio")
            .modules(&["time", "sleep"])
            .name("sleep_until")
            .build(),
        clock: Clock::Tokio,
    },
];

/// Returns whether the nearest function around `node` starts with the
/// Tokio clock paused
fn in_paused_test(node: &DecoratedNode<'_>) -> bool {
    let mut level = node.parent();
    while let Some(current) = level {
        if current.kind() == "function_item" {
            return attribute::outer(&current).iter().any(starts_paused);
        }
        level = current.parent();
    }
    false
}

/// Returns whether `attribute` is a `test` attribute whose arguments hold
/// `start_paused = true`
fn starts_paused(attribute: &DecoratedNode<'_>) -> bool {
    if attribute::name(attribute) != Some("test") {
        return false;
    }
    let Some(arguments) = attribute.child_by_field_name("arguments") else {
        return false;
    };
    let tokens: Vec<&str> = (0..arguments.child_count() as u32)
        .filter_map(|index| arguments.child(index))
        .map(|token| token.text())
        .collect();

    tokens
        .windows(3)
        .any(|window| window == ["start_paused", "=", "true"])
}

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, TargetKind, TypePath};
    use stiles_testing::{assert_diagnostic, execute, parse_at};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// The path the tests give a file the rule checks
    const LIBRARY: &str = "/work/project/crates/server/src/serve.rs";

    /// Returns what the provider attaches to a name of the function that `path` spells
    ///
    /// The path spells the crate, the modules, and the name of the
    /// definition, as `std::thread::functions::sleep`. The crate `sample`
    /// is the checked one.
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

    /// Returns the spellings that every test resolves, each to its definition
    fn standard_names() -> Vec<(&'static str, Resolution)> {
        vec![
            ("thread::sleep", function("std::thread::functions::sleep")),
            (
                "std::thread::sleep",
                function("std::thread::functions::sleep"),
            ),
            ("tokio::time::sleep", function("tokio::time::sleep::sleep")),
            (
                "tokio::time::sleep_until",
                function("tokio::time::sleep::sleep_until"),
            ),
            ("tokio::time::pause", function("tokio::time::clock::pause")),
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

    /// Returns the diagnostics the rule reports for `source`
    ///
    /// The tree resolves the standard names, and `names` on top. A spelling
    /// in `names` replaces the standard resolution of that spelling. Then
    /// `attach` adds more, such as the marks of test code.
    fn run(
        source: &str,
        names: &[(&str, Resolution)],
        attach: impl FnOnce(&mut DecoratedTree),
    ) -> Vec<Diagnostic> {
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        let mut all = standard_names();
        all.extend(names.iter().cloned());
        resolve(&mut tree, &all);
        attach(&mut tree);
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(TestSleep))];
        execute(&tree, &mut passes)
    }

    /// Returns the text of each call that the rule reports in `source`,
    /// whose function `waits` the provider would mark as a test
    ///
    /// The names in `names` resolve on top of the standard names.
    fn flagged_in_test_resolving(source: &str, names: &[(&str, Resolution)]) -> Vec<String> {
        let opening = match source.contains("async fn waits") {
            true => "async fn waits",
            false => "fn waits",
        };
        run(source, names, |tree| test_decorations::mark(tree, opening))
            .iter()
            .map(|diagnostic| {
                let span = diagnostic.span();
                source[span.start()..span.end()].to_owned()
            })
            .collect()
    }

    /// Returns the text of each call that the rule reports in `source`,
    /// whose function `waits` the provider would mark as a test
    fn flagged_in_test(source: &str) -> Vec<String> {
        flagged_in_test_resolving(source, &[])
    }

    /// Runs the rule on a documented half, which the provider would mark
    /// as a test
    fn run_documented(source: &str) -> Vec<Diagnostic> {
        run(source, &[], |tree| test_decorations::mark(tree, "fn "))
    }

    #[test]
    fn call_of_a_local_function_with_the_same_name_is_not_flagged() {
        let flagged = flagged_in_test_resolving(
            "#[test]\nfn waits() {\n    thread::sleep(delay);\n}\n",
            &[("thread::sleep", function("sample::thread::sleep"))],
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn diagnostic_has_rule_id_severity_and_span() {
        let source = "#[test]\nfn waits() {\n    thread::sleep(delay);\n}\n";

        let diagnostics = run(source, &[], |tree| test_decorations::mark(tree, "fn waits"));

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.test-sleep")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 25..45);
    }

    #[test]
    fn diagnostic_of_a_thread_sleep_states_the_convention() {
        let source = "#[test]\nfn waits() {\n    thread::sleep(delay);\n}\n";

        let diagnostics = run(source, &[], |tree| test_decorations::mark(tree, "fn waits"));

        assert_eq!(
            diagnostics[0].message(),
            "a test waits for the event, not for a fixed time: wait on a channel, a `JoinHandle`, or a readiness future with a timeout"
        );
    }

    #[test]
    fn diagnostic_of_a_tokio_sleep_states_the_convention() {
        let source =
            "#[tokio::test]\nasync fn waits() {\n    tokio::time::sleep(delay).await;\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::mark(tree, "async fn waits")
        });

        assert_eq!(
            diagnostics[0].message(),
            "a test waits for the event, not for a fixed time: wait on a channel, a `JoinHandle`, or a readiness future with a timeout, or pause the Tokio clock with `#[tokio::test(start_paused = true)]`"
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

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn every_sleep_is_flagged() {
        let sleeps = [
            "std::thread::sleep",
            "std::thread::functions::sleep",
            "tokio::time::sleep::sleep",
            "tokio::time::sleep::sleep_until",
        ];

        let flagged: Vec<&str> = sleeps
            .into_iter()
            .filter(|sleep| {
                !flagged_in_test_resolving(
                    "#[test]\nfn waits() {\n    nap(delay);\n}\n",
                    &[("nap", function(sleep))],
                )
                .is_empty()
            })
            .collect();

        assert_eq!(flagged, sleeps);
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn reads_returns_the_resolution_and_the_test_code() {
        use stiles_rust::decorations::{Target, TestCode};

        let reads = stiles_plugin::DeclaresRules::reads(&TestSleep);

        assert_eq!(
            reads,
            stiles_plugin::Reads::of::<Resolution>()
                .and::<Target>()
                .and::<TestCode>()
        );
    }

    #[test]
    fn sleep_after_a_pause_in_the_body_is_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test]\nasync fn waits() {\n    tokio::time::pause();\n    tokio::time::sleep(delay).await;\n}\n",
        );

        assert_eq!(flagged, vec!["tokio::time::sleep(delay)"]);
    }

    #[test]
    fn sleep_in_a_closure_of_a_paused_test_is_not_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test(start_paused = true)]\nasync fn waits() {\n    let nap = || tokio::time::sleep(delay);\n}\n",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn sleep_in_a_function_inside_a_paused_test_is_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test(start_paused = true)]\nasync fn waits() {\n    fn nap() {\n        thread::sleep(delay);\n    }\n}\n",
        );

        assert_eq!(flagged, vec!["thread::sleep(delay)"]);
    }

    #[test]
    fn sleep_in_a_paused_test_is_not_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test(start_paused = true)]\nasync fn waits() {\n    tokio::time::sleep(delay).await;\n}\n",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn sleep_in_a_paused_test_of_an_imported_attribute_is_not_flagged() {
        let flagged = flagged_in_test(
            "#[test(start_paused = true)]\nasync fn waits() {\n    tokio::time::sleep(delay).await;\n}\n",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn sleep_in_a_paused_test_with_more_arguments_is_not_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test(flavor = \"current_thread\", start_paused = true)]\nasync fn waits() {\n    tokio::time::sleep(delay).await;\n}\n",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn sleep_in_a_test_after_a_paused_test_is_flagged() {
        let source = "#[tokio::test(start_paused = true)]\nasync fn paused() {}\n\n#[tokio::test]\nasync fn waits() {\n    tokio::time::sleep(delay).await;\n}\n";

        let flagged = flagged_in_test(source);

        assert_eq!(flagged, vec!["tokio::time::sleep(delay)"]);
    }

    #[test]
    fn sleep_in_a_test_module_is_flagged() {
        let source = "#[cfg(test)]\nmod tests {\n    fn settle() {\n        thread::sleep(delay);\n    }\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::mark(tree, "mod tests")
        });

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn sleep_in_a_test_that_names_a_paused_clock_elsewhere_is_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test]\n#[other(start_paused = true)]\nasync fn waits() {\n    tokio::time::sleep(delay).await;\n}\n",
        );

        assert_eq!(flagged, vec!["tokio::time::sleep(delay)"]);
    }

    #[test]
    fn sleep_in_a_test_whose_clock_runs_is_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test(start_paused = false)]\nasync fn waits() {\n    tokio::time::sleep(delay).await;\n}\n",
        );

        assert_eq!(flagged, vec!["tokio::time::sleep(delay)"]);
    }

    #[test]
    fn sleep_in_an_integration_test_is_flagged() {
        let source = "fn settle() {\n    thread::sleep(delay);\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::target(tree, [TargetKind::IntegrationTest]);
        });

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn sleep_in_shipped_code_is_not_flagged() {
        let source = "fn retry() {\n    thread::sleep(delay);\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::target(tree, [TargetKind::Library]);
        });

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn sleep_inside_a_macro_is_not_flagged() {
        let flagged =
            flagged_in_test("#[test]\nfn waits() {\n    run!(thread::sleep(delay));\n}\n");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn sleep_until_in_a_tokio_test_is_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test]\nasync fn waits() {\n    tokio::time::sleep_until(deadline).await;\n}\n",
        );

        assert_eq!(flagged, vec!["tokio::time::sleep_until(deadline)"]);
    }

    #[test]
    fn sleep_without_a_resolution_is_not_flagged() {
        let source = "#[test]\nfn waits() {\n    thread::sleep(delay);\n}\n";
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        test_decorations::mark(&mut tree, "fn waits");
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(TestSleep))];

        let diagnostics = execute(&tree, &mut passes);

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn sleep_without_test_decorations_is_not_flagged() {
        let source = "#[test]\nfn waits() {\n    thread::sleep(delay);\n}\n";

        let diagnostics = run(source, &[], |_| {});

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn thread_sleep_in_a_paused_test_is_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test(start_paused = true)]\nasync fn waits() {\n    thread::sleep(delay);\n}\n",
        );

        assert_eq!(flagged, vec!["thread::sleep(delay)"]);
    }

    #[test]
    fn thread_sleep_in_a_test_is_flagged() {
        let flagged = flagged_in_test(
            "#[test]\nfn waits() {\n    std::thread::sleep(Duration::from_millis(500));\n}\n",
        );

        assert_eq!(
            flagged,
            vec!["std::thread::sleep(Duration::from_millis(500))"]
        );
    }

    #[test]
    fn tokio_sleep_in_a_tokio_test_is_flagged() {
        let flagged = flagged_in_test(
            "#[tokio::test]\nasync fn waits() {\n    tokio::time::sleep(Duration::from_millis(500)).await;\n}\n",
        );

        assert_eq!(
            flagged,
            vec!["tokio::time::sleep(Duration::from_millis(500))"]
        );
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<TestSleep>();
    }

    #[test]
    fn trait_send_clock() {
        fn assert_send<T: Send>() {}
        assert_send::<Clock>();
    }

    #[test]
    fn trait_send_sleep() {
        fn assert_send<T: Send>() {}
        assert_send::<Sleep>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<TestSleep>();
    }

    #[test]
    fn trait_sync_clock() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<Clock>();
    }

    #[test]
    fn trait_sync_sleep() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<Sleep>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<TestSleep>();
    }

    #[test]
    fn trait_unpin_clock() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<Clock>();
    }

    #[test]
    fn trait_unpin_sleep() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<Sleep>();
    }
}
