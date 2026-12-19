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
/// assert_eq!(env_mutation::RULE_ID.as_str(), "lint.env-mutation");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.env-mutation");

/// Flags a call that changes the environment of the whole process
///
/// `std::env::set_var` and `std::env::remove_var` change the environment
/// that every thread of the process shares. A thread that reads the
/// environment at the same time can crash, which is why the 2024 edition
/// makes both functions `unsafe`. In tests the damage is common: the tests
/// of one binary run on parallel threads, so one test changes the settings
/// of every other test. Shipped code shares the environment in the same way.
///
/// The rule reports a call to either function, in test code and in shipped
/// code alike. Its message asks for the setting as a value instead. For a
/// child process, it points to `std::process::Command::env` or
/// `std::process::Command::env_remove`, which change only the environment of
/// the child.
///
/// A call counts when the `Resolution` decoration of the called name
/// identifies the definition of the function. Rust-analyzer resolves it, so
/// `use std::env`, `use std::env::set_var`, and a rename reach the
/// definition. A local function with the same name resolves to itself
/// instead, and a name without the decoration keeps the rule silent. Code
/// inside a macro argument or a macro body is invisible to the rule.
/// Tree-sitter does not parse it as code, and the provider resolves no name
/// in it.
///
/// # Examples
///
/// ```text
/// // DON'T
/// #[test]
/// fn load_with_data_dir_reads_the_dir() {
///     unsafe { env::set_var("APP_DATA_DIR", "/tmp/app-test") };
///
///     let config = Config::from_env();
///
///     assert_eq!(config.data_dir, Path::new("/tmp/app-test"));
/// }
///
/// // DO
/// #[test]
/// fn load_with_data_dir_reads_the_dir() {
///     let vars = HashMap::from([("APP_DATA_DIR", "/tmp/app-test")]);
///
///     let config = Config::from_vars(&vars);
///
///     assert_eq!(config.data_dir, Path::new("/tmp/app-test"));
/// }
/// ```
///
/// The rule reads what each called name resolves to, which the Rust
/// provider attaches as decorations. This example attaches it by hand.
///
/// ```
/// use env_mutation::EnvMutation;
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, Resolution, TypePath};
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
///
/// let mut tree = parse("fn f() { std::env::remove_var(\"HOME\"); }", Language::Rust);
/// let function = tree.root_node().named_child(0).unwrap();
/// let statement = function.child_by_field_name("body").unwrap().named_child(0).unwrap();
/// let call = statement.named_child(0).unwrap();
/// let name = call.child_by_field_name("function").unwrap().id();
/// let remove_var = Resolution::builder()
///     .kind(DefinitionKind::Function)
///     .origin(DefinitionOrigin::OtherCrate)
///     .krate("std")
///     .path(TypePath::builder().krate("std").modules(["env"]).name("remove_var").build())
///     .build();
/// tree.decorations_mut().insert(name, remove_var);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(EnvMutation));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct EnvMutation;

impl RustLintPass for EnvMutation {
    fn check_call_expression(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let called = match node.child_by_field_name("function") {
            Some(generic) if generic.kind() == "generic_function" => {
                generic.child_by_field_name("function")
            }
            function => function,
        };
        let Some(mutation) = called
            .and_then(|name| name.decoration::<Resolution>())
            .and_then(|resolution| resolution.path())
            .and_then(|path| MUTATIONS.iter().find(|known| *path == known.definition))
        else {
            return Vec::new();
        };

        vec![
            Diagnostic::builder()
                .rule_id(RULE_ID)
                .severity(Severity::Error)
                .message(format!(
                    "`{}` changes the environment that every thread of the process shares; pass the setting as a value instead, or use `{}` to change only the environment of a child process",
                    mutation.public, mutation.child
                ))
                .span(node.span())
                .build(),
        ]
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for EnvMutation {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<Resolution>()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [EnvMutation]];

/// A function that changes the environment of the process, with the method
/// that changes only the environment of a child process
struct Mutation {
    /// The path of the definition, which `Resolution` gives
    ///
    /// A release of `std` that moves the definition to another module needs
    /// a new entry, or the rule misses the calls of that release.
    definition: TypePathRef<'static>,
    /// The public path that a caller writes
    public: &'static str,
    /// The method of `std::process::Command` that does the same for a child
    child: &'static str,
}

/// Every function that the rule reports
const MUTATIONS: [Mutation; 2] = [
    Mutation {
        definition: TypePathRef::builder()
            .krate("std")
            .modules(&["env"])
            .name("set_var")
            .build(),
        public: "std::env::set_var",
        child: "std::process::Command::env",
    },
    Mutation {
        definition: TypePathRef::builder()
            .krate("std")
            .modules(&["env"])
            .name("remove_var")
            .build(),
        public: "std::env::remove_var",
        child: "std::process::Command::env_remove",
    },
];

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, TargetKind, TypePath};
    use stiles_testing::{assert_diagnostic, execute, parse_at};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// The path the tests give a file the rule checks
    const LIBRARY: &str = "/work/project/crates/config/src/load.rs";

    /// Returns what the provider attaches to a name of the item that `path` spells
    ///
    /// The path spells the crate, the modules, and the name of the
    /// definition, as `std::env::set_var`. The crate `sample` is the
    /// checked one.
    fn item(kind: DefinitionKind, path: &str) -> Resolution {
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

    /// Returns what the provider attaches to a name of the function that `path` spells
    fn function(path: &str) -> Resolution {
        item(DefinitionKind::Function, path)
    }

    /// Returns the spellings that every test resolves, each to its definition
    ///
    /// They cover the full path and the path after `use std::env`.
    fn standard_names() -> Vec<(&'static str, Resolution)> {
        vec![
            ("std::env::set_var", function("std::env::set_var")),
            ("env::set_var", function("std::env::set_var")),
            ("std::env::remove_var", function("std::env::remove_var")),
            ("env::remove_var", function("std::env::remove_var")),
            ("std::env::var", function("std::env::var")),
            ("env::var", function("std::env::var")),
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
            vec![Box::new(RustLintPassAdapter::new(EnvMutation))];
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

    /// Returns the messages the rule reports for `source`, which resolves
    /// the standard names and gets what `attach` adds, such as the marks of
    /// test code
    fn messages_attaching(source: &str, attach: impl FnOnce(&mut DecoratedTree)) -> Vec<String> {
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        resolve(&mut tree, &standard_names());
        attach(&mut tree);
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(EnvMutation))];
        execute(&tree, &mut passes)
            .iter()
            .map(|diagnostic| diagnostic.message().to_owned())
            .collect()
    }

    /// The finding text for a call of `std::env::set_var`
    const SET_VAR_MESSAGE: &str = "`std::env::set_var` changes the environment that every thread of the process shares; pass the setting as a value instead, or use `std::process::Command::env` to change only the environment of a child process";

    /// The finding text for a call of `std::env::remove_var`
    const REMOVE_VAR_MESSAGE: &str = "`std::env::remove_var` changes the environment that every thread of the process shares; pass the setting as a value instead, or use `std::process::Command::env_remove` to change only the environment of a child process";

    #[test]
    fn call_inside_a_macro_is_not_flagged() {
        let messages = messages("fn f() { run!(std::env::set_var(\"HOME\", \"/tmp\")); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_of_a_local_function_with_the_same_name_is_not_flagged() {
        let source =
            "fn set_var(key: &str, value: &str) {}\nfn f() { set_var(\"HOME\", \"/tmp\"); }";

        let messages = messages_resolving(source, &[("set_var", function("sample::set_var"))]);

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn call_with_a_turbofish_is_flagged() {
        let messages =
            messages("fn f() { unsafe { std::env::set_var::<&str, &str>(\"HOME\", \"/tmp\") }; }");

        assert_eq!(messages, vec![SET_VAR_MESSAGE]);
    }

    #[test]
    fn call_without_a_resolution_is_not_flagged() {
        let tree = parse_at(
            LIBRARY,
            "fn f() { unsafe { std::env::set_var(\"HOME\", \"/tmp\") }; }",
            Language::Rust,
        );
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(EnvMutation))];

        let diagnostics = execute(&tree, &mut passes);

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn command_env_is_not_flagged() {
        let source = "fn f() { Command::new(\"app\").env(\"HOME\", \"/tmp\").env_remove(\"PATH\").spawn(); }";

        let messages = messages_resolving(
            source,
            &[
                (
                    "env",
                    item(DefinitionKind::Method, "std::process::Command::env"),
                ),
                (
                    "env_remove",
                    item(DefinitionKind::Method, "std::process::Command::env_remove"),
                ),
            ],
        );

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn diagnostic_has_rule_id_severity_and_span() {
        let diagnostics = diagnostics_resolving("fn f() { std::env::remove_var(\"HOME\"); }", &[]);

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.env-mutation")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 9..37);
    }

    #[test]
    fn diagnostic_is_reported_once_per_call() {
        let source = "fn f() {\n    unsafe { env::set_var(\"A\", \"1\") };\n    unsafe { env::set_var(\"B\", \"2\") };\n}";

        let diagnostics = diagnostics_resolving(source, &[]);

        assert_eq!(diagnostics.len(), 2);
    }

    fn run_documented(source: &str) -> Vec<Diagnostic> {
        let mut tree = stiles_testing::parse(source, Language::Rust);
        resolve(&mut tree, &standard_names());
        execute(
            &tree,
            &mut [Box::new(RustLintPassAdapter::new(EnvMutation))],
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
    fn env_var_is_not_flagged() {
        let messages = messages("fn f() { let home = std::env::var(\"HOME\"); }");

        assert!(messages.is_empty(), "{messages:?}");
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn reads_returns_the_resolution() {
        let reads = stiles_plugin::DeclaresRules::reads(&EnvMutation);

        assert_eq!(reads, stiles_plugin::Reads::of::<Resolution>());
    }

    #[test]
    fn remove_var_after_a_use_in_a_test_is_flagged() {
        let source =
            "use std::env;\n#[test]\nfn loads() {\n    unsafe { env::remove_var(\"HOME\") };\n}";

        let messages = messages_attaching(source, |tree| test_decorations::mark(tree, "fn loads"));

        assert_eq!(messages, vec![REMOVE_VAR_MESSAGE]);
    }

    #[test]
    fn remove_var_after_a_use_is_flagged() {
        let source = "use std::env;\nfn f() { unsafe { env::remove_var(\"HOME\") }; }";

        let messages = messages(source);

        assert_eq!(messages, vec![REMOVE_VAR_MESSAGE]);
    }

    #[test]
    fn remove_var_imported_by_name_is_flagged() {
        let source = "use std::env::remove_var;\nfn f() { unsafe { remove_var(\"HOME\") }; }";

        let messages =
            messages_resolving(source, &[("remove_var", function("std::env::remove_var"))]);

        assert_eq!(messages, vec![REMOVE_VAR_MESSAGE]);
    }

    #[test]
    fn remove_var_in_a_test_is_flagged() {
        let source = "#[test]\nfn loads() {\n    unsafe { std::env::remove_var(\"HOME\") };\n}";

        let messages = messages_attaching(source, |tree| test_decorations::mark(tree, "fn loads"));

        assert_eq!(messages, vec![REMOVE_VAR_MESSAGE]);
    }

    #[test]
    fn remove_var_in_an_integration_test_is_flagged() {
        let source = "#[test]\nfn loads() {\n    unsafe { std::env::remove_var(\"HOME\") };\n}";

        let messages = messages_attaching(source, |tree| {
            test_decorations::target(tree, [TargetKind::IntegrationTest]);
        });

        assert_eq!(messages, vec![REMOVE_VAR_MESSAGE]);
    }

    #[test]
    fn remove_var_is_flagged() {
        let messages = messages("fn f() { unsafe { std::env::remove_var(\"HOME\") }; }");

        assert_eq!(messages, vec![REMOVE_VAR_MESSAGE]);
    }

    #[test]
    fn set_var_after_a_renaming_use_is_flagged() {
        let source =
            "use std::env::set_var as put;\nfn f() { unsafe { put(\"HOME\", \"/tmp\") }; }";

        let messages = messages_resolving(source, &[("put", function("std::env::set_var"))]);

        assert_eq!(messages, vec![SET_VAR_MESSAGE]);
    }

    #[test]
    fn set_var_after_a_use_in_a_test_is_flagged() {
        let source = "use std::env;\n#[test]\nfn loads() {\n    unsafe { env::set_var(\"HOME\", \"/tmp\") };\n}";

        let messages = messages_attaching(source, |tree| test_decorations::mark(tree, "fn loads"));

        assert_eq!(messages, vec![SET_VAR_MESSAGE]);
    }

    #[test]
    fn set_var_after_a_use_is_flagged() {
        let source = "use std::env;\nfn f() { unsafe { env::set_var(\"HOME\", \"/tmp\") }; }";

        let messages = messages(source);

        assert_eq!(messages, vec![SET_VAR_MESSAGE]);
    }

    #[test]
    fn set_var_in_a_test_is_flagged() {
        let source =
            "#[test]\nfn loads() {\n    unsafe { std::env::set_var(\"HOME\", \"/tmp\") };\n}";

        let messages = messages_attaching(source, |tree| test_decorations::mark(tree, "fn loads"));

        assert_eq!(messages, vec![SET_VAR_MESSAGE]);
    }

    #[test]
    fn set_var_is_flagged() {
        let messages = messages("fn f() { unsafe { std::env::set_var(\"HOME\", \"/tmp\") }; }");

        assert_eq!(messages, vec![SET_VAR_MESSAGE]);
    }

    #[test]
    fn set_var_without_unsafe_is_flagged() {
        let messages = messages("fn f() { std::env::set_var(\"HOME\", \"/tmp\"); }");

        assert_eq!(messages, vec![SET_VAR_MESSAGE]);
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<EnvMutation>();
    }

    #[test]
    fn trait_send_mutation() {
        fn assert_send<T: Send>() {}
        assert_send::<Mutation>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<EnvMutation>();
    }

    #[test]
    fn trait_sync_mutation() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<Mutation>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<EnvMutation>();
    }

    #[test]
    fn trait_unpin_mutation() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<Mutation>();
    }
}
