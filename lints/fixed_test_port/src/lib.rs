use std::net::SocketAddr;

#[cfg(feature = "plugin")]
use stiles_rust::ReadsTestCode as _;
use stiles_rust::decorations::{Resolution, TypePath, TypePathRef};
use stiles_rust::{RuleId, RustLintPass, is_test_code};
use stiles_types::{DecoratedNode, Diagnostic, Severity};

/// The id that every diagnostic of this rule carries
///
/// A project refers to the rule by this id when it configures the rule.
///
/// # Examples
///
/// ```
/// assert_eq!(fixed_test_port::RULE_ID.as_str(), "lint.fixed-test-port");
/// ```
pub const RULE_ID: RuleId = RuleId::new("lint.fixed-test-port");

/// Flags a fixed port on a local address that a test binds or connects to
///
/// A test that binds `127.0.0.1:8080` fails when another test, another run,
/// or another program already holds that port. The tests of one binary run
/// on parallel threads, so the test fails on some runs only. A test binds
/// port 0 instead, so that the system gives it a free port, and reads the
/// address back with `local_addr()`. A test that connects takes that
/// address from the listener that it bound.
///
/// A loopback address reaches only the same machine, such as `127.0.0.1`.
/// A wildcard address binds every interface of the machine, such as
/// `0.0.0.0`. The rule reports a string literal that holds a loopback or
/// wildcard address with a port other than 0. Examples are `127.0.0.1:8080`,
/// `localhost:8080`, `0.0.0.0:8080`, and `[::1]:8080`. The rule reports
/// such a literal when a test passes it to one of these functions:
///
/// - `bind` of `std::net::TcpListener` and `std::net::UdpSocket`
/// - `connect` of `std::net::TcpStream` and `std::net::UdpSocket`
/// - `bind` of `tokio::net::TcpListener` and `tokio::net::UdpSocket`
/// - `connect` of `tokio::net::TcpStream` and `tokio::net::UdpSocket`
///
/// A literal that the test only parses, such as
/// `"127.0.0.1:8080".parse::<SocketAddr>()`, does not count, and neither
/// does a port in a tuple, such as `(Ipv4Addr::LOCALHOST, 8080)`. A literal
/// with an escape keeps the rule silent.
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
/// benches. A program that ships may listen on a fixed port on purpose.
///
/// # Examples
///
/// ```text
/// // DON'T
/// #[test]
/// fn get_with_running_server_returns_ok() {
///     let listener = TcpListener::bind("127.0.0.1:8080").unwrap();
///     spawn_server(listener);
///
///     let response = get("http://127.0.0.1:8080/");
///
///     assert_eq!(response.status(), 200);
/// }
///
/// // DO
/// #[test]
/// fn get_with_running_server_returns_ok() {
///     let listener = TcpListener::bind("127.0.0.1:0").unwrap();
///     let address = listener.local_addr().unwrap();
///     spawn_server(listener);
///
///     let response = get(&format!("http://{address}/"));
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
/// use fixed_test_port::FixedTestPort;
/// use stiles_rust::RustLintPassAdapter;
/// use stiles_rust::decorations::{
///     DefinitionKind, DefinitionOrigin, Resolution, TestCode, TypePath,
/// };
/// use stiles_testing::{execute, parse};
/// use stiles_types::{Language, LintPass};
///
/// let mut tree = parse(
///     "fn t() { std::net::TcpListener::bind(\"127.0.0.1:8080\"); }",
///     Language::Rust,
/// );
/// let function = tree.root_node().named_child(0).unwrap();
/// let statement = function.child_by_field_name("body").unwrap().named_child(0).unwrap();
/// let call = statement.named_child(0).unwrap();
/// let name = call.child_by_field_name("function").unwrap().id();
/// let function = function.id();
/// let bind = Resolution::builder()
///     .kind(DefinitionKind::AssociatedFunction)
///     .origin(DefinitionOrigin::OtherCrate)
///     .krate("std")
///     .path(TypePath::builder().krate("std").modules(["net", "tcp", "TcpListener"]).name("bind").build())
///     .build();
/// tree.decorations_mut().insert(name, bind);
/// tree.decorations_mut().insert(function, TestCode::Marked);
/// let pass: Box<dyn LintPass> = Box::new(RustLintPassAdapter::new(FixedTestPort));
/// let mut passes = vec![pass];
///
/// let diagnostics = execute(&tree, &mut passes);
///
/// assert_eq!(diagnostics.len(), 1);
/// ```
pub struct FixedTestPort;

impl RustLintPass for FixedTestPort {
    fn check_call_expression(&mut self, node: &DecoratedNode<'_>) -> Vec<Diagnostic> {
        let opens_socket = called_path(node)
            .is_some_and(|path| SOCKET_OPENERS.iter().any(|known| *path == *known));
        if !opens_socket || !is_test_code(node) {
            return Vec::new();
        }
        let Some(arguments) = node.child_by_field_name("arguments") else {
            return Vec::new();
        };

        arguments
            .named_children()
            .iter()
            .filter(|argument| string_content(argument).is_some_and(is_fixed_local_port))
            .map(|literal| {
                Diagnostic::builder()
                    .rule_id(RULE_ID)
                    .severity(Severity::Error)
                    .message(MESSAGE)
                    .span(literal.span())
                    .build()
            })
            .collect()
    }
}

#[cfg(feature = "plugin")]
impl stiles_plugin::DeclaresRules for FixedTestPort {
    fn rules(&self) -> Vec<RuleId> {
        vec![RULE_ID]
    }

    fn reads(&self) -> stiles_plugin::Reads {
        stiles_plugin::Reads::of::<Resolution>().and_test_code()
    }
}

#[cfg(feature = "plugin")]
stiles_plugin::export_lints![rust: [FixedTestPort]];

/// The text of every finding, which states the convention and its fix
const MESSAGE: &str = "a test takes a free port from the system, not a fixed one: bind port 0, \
                       read the address back with `local_addr()`, and connect to that address";

/// The functions that bind or connect a socket to the address they take
///
/// Each path is the path of the definition, which `Resolution` gives. A
/// crate that moves the definition to another module needs a new entry, or
/// the rule misses the calls of its new version.
const SOCKET_OPENERS: [TypePathRef<'static>; 8] = [
    TypePathRef::builder()
        .krate("std")
        .modules(&["net", "tcp", "TcpListener"])
        .name("bind")
        .build(),
    TypePathRef::builder()
        .krate("std")
        .modules(&["net", "tcp", "TcpStream"])
        .name("connect")
        .build(),
    TypePathRef::builder()
        .krate("std")
        .modules(&["net", "udp", "UdpSocket"])
        .name("bind")
        .build(),
    TypePathRef::builder()
        .krate("std")
        .modules(&["net", "udp", "UdpSocket"])
        .name("connect")
        .build(),
    TypePathRef::builder()
        .krate("tokio")
        .modules(&["net", "tcp", "listener", "TcpListener"])
        .name("bind")
        .build(),
    TypePathRef::builder()
        .krate("tokio")
        .modules(&["net", "tcp", "stream", "TcpStream"])
        .name("connect")
        .build(),
    TypePathRef::builder()
        .krate("tokio")
        .modules(&["net", "udp", "UdpSocket"])
        .name("bind")
        .build(),
    TypePathRef::builder()
        .krate("tokio")
        .modules(&["net", "udp", "UdpSocket"])
        .name("connect")
        .build(),
];

/// Returns the path of the definition that `call` calls, which `Resolution` gives
///
/// The called name of a method call is the method, as `connect` in
/// `socket.connect(..)`.
fn called_path<'a>(call: &DecoratedNode<'a>) -> Option<&'a TypePath> {
    let function = call.child_by_field_name("function")?;
    let name = match function.kind() {
        "field_expression" => function.child_by_field_name("field")?,
        _ => function,
    };

    name.decoration::<Resolution>()?.path()
}

/// Returns the text inside the quotes of `node` when it is a string literal
/// without an escape
///
/// Tree-sitter splits a string literal into its content and its escapes,
/// so a literal without an escape holds one `string_content`.
fn string_content<'a>(node: &DecoratedNode<'a>) -> Option<&'a str> {
    let [content] = node.named_children()[..] else {
        return None;
    };

    (content.kind() == "string_content").then(|| content.text())
}

/// Returns whether `address` holds a loopback or wildcard host with a port
/// other than 0
fn is_fixed_local_port(address: &str) -> bool {
    match address.parse::<SocketAddr>() {
        Ok(socket) => {
            socket.port() != 0 && (socket.ip().is_loopback() || socket.ip().is_unspecified())
        }
        Err(_) => address.rsplit_once(':').is_some_and(|(host, port)| {
            host.eq_ignore_ascii_case("localhost")
                && port.parse::<u16>().is_ok_and(|port| port != 0)
        }),
    }
}

#[cfg(test)]
mod tests {
    use stiles_rust::RustLintPassAdapter;
    use stiles_rust::decorations::{DefinitionKind, DefinitionOrigin, TargetKind};
    use stiles_testing::{assert_diagnostic, execute, parse_at};
    use stiles_types::{DecoratedTree, Language, LintPass};

    use super::*;

    /// The path the tests give a file the rule checks
    const LIBRARY: &str = "/work/project/crates/server/src/listen.rs";

    /// Returns what the provider attaches to a name of the item that `path` spells
    ///
    /// The path spells the crate, the modules, and the name of the
    /// definition, as `std::net::tcp::TcpListener::bind`. The crate `sample`
    /// is the checked one.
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

    /// Returns what the provider attaches to a name of the associated
    /// function that `path` spells
    fn associated(path: &str) -> Resolution {
        item(DefinitionKind::AssociatedFunction, path)
    }

    /// Returns the spellings that every test resolves, each to its definition
    fn standard_names() -> Vec<(&'static str, Resolution)> {
        vec![
            (
                "TcpListener::bind",
                associated("std::net::tcp::TcpListener::bind"),
            ),
            (
                "TcpStream::connect",
                associated("std::net::tcp::TcpStream::connect"),
            ),
            (
                "UdpSocket::bind",
                associated("std::net::udp::UdpSocket::bind"),
            ),
            (
                "connect",
                item(DefinitionKind::Method, "std::net::udp::UdpSocket::connect"),
            ),
            (
                "UdpSocket::connect",
                item(DefinitionKind::Method, "std::net::udp::UdpSocket::connect"),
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
            vec![Box::new(RustLintPassAdapter::new(FixedTestPort))];
        execute(&tree, &mut passes)
    }

    /// Returns the text of each literal that the rule reports in `body`
    ///
    /// The body stands in a test function, and `names` resolve on top of the
    /// standard names.
    fn flagged_in_test_resolving(body: &str, names: &[(&str, Resolution)]) -> Vec<String> {
        let source = format!("#[test]\nfn serves() {{\n    {body}\n}}\n");
        run(&source, names, |tree| {
            test_decorations::mark(tree, "fn serves")
        })
        .iter()
        .map(|diagnostic| {
            let span = diagnostic.span();
            source[span.start()..span.end()].to_owned()
        })
        .collect()
    }

    /// Returns the text of each literal that the rule reports in `body`,
    /// which stands in a test function
    fn flagged_in_test(body: &str) -> Vec<String> {
        flagged_in_test_resolving(body, &[])
    }

    /// Runs the rule on a documented half, which the provider would mark
    /// as a test
    fn run_documented(source: &str) -> Vec<Diagnostic> {
        run(source, &[], |tree| test_decorations::mark(tree, "fn "))
    }

    #[test]
    fn address_in_a_variable_is_not_flagged() {
        let flagged = flagged_in_test(
            "let address = \"127.0.0.1:8080\";\n    let listener = TcpListener::bind(address);",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn address_of_another_host_is_not_flagged() {
        let flagged = flagged_in_test(
            "TcpStream::connect(\"192.0.2.1:8080\");\n    TcpStream::connect(\"example.com:443\");",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn address_with_an_escape_is_not_flagged() {
        let flagged = flagged_in_test("TcpListener::bind(\"127.0.0.1:80\\x38\\x30\");");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn bind_in_a_test_is_flagged() {
        let flagged = flagged_in_test("let listener = TcpListener::bind(\"127.0.0.1:8080\");");

        assert_eq!(flagged, vec!["\"127.0.0.1:8080\""]);
    }

    #[test]
    fn bind_in_a_test_module_is_flagged() {
        let source = "#[cfg(test)]\nmod tests {\n    fn server() {\n        TcpListener::bind(\"127.0.0.1:8080\");\n    }\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::mark(tree, "mod tests")
        });

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn bind_in_an_integration_test_is_flagged() {
        let source = "fn server() {\n    TcpListener::bind(\"127.0.0.1:8080\");\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::target(tree, [TargetKind::IntegrationTest]);
        });

        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn bind_in_shipped_code_is_not_flagged() {
        let source = "fn serve() {\n    TcpListener::bind(\"127.0.0.1:8080\");\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::target(tree, [TargetKind::Library]);
        });

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn bind_inside_a_macro_is_not_flagged() {
        let flagged = flagged_in_test("run!(TcpListener::bind(\"127.0.0.1:8080\"));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn bind_of_a_raw_string_is_flagged() {
        let flagged = flagged_in_test("TcpListener::bind(r\"127.0.0.1:8080\");");

        assert_eq!(flagged, vec!["r\"127.0.0.1:8080\""]);
    }

    #[test]
    fn bind_of_a_tuple_is_not_flagged() {
        let flagged = flagged_in_test("TcpListener::bind((Ipv4Addr::LOCALHOST, 8080));");

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn bind_of_port_zero_is_not_flagged() {
        let flagged = flagged_in_test(
            "TcpListener::bind(\"127.0.0.1:0\");\n    TcpListener::bind(\"localhost:0\");",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn bind_without_a_resolution_is_not_flagged() {
        let source = "#[test]\nfn serves() {\n    TcpListener::bind(\"127.0.0.1:8080\");\n}\n";
        let mut tree = parse_at(LIBRARY, source, Language::Rust);
        test_decorations::mark(&mut tree, "fn serves");
        let mut passes: Vec<Box<dyn LintPass>> =
            vec![Box::new(RustLintPassAdapter::new(FixedTestPort))];

        let diagnostics = execute(&tree, &mut passes);

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn bind_without_test_decorations_is_not_flagged() {
        let source = "#[test]\nfn serves() {\n    TcpListener::bind(\"127.0.0.1:8080\");\n}\n";

        let diagnostics = run(source, &[], |_| {});

        stiles_testing::assert_no_diagnostics(&diagnostics);
    }

    #[test]
    fn call_of_a_local_function_with_the_same_name_is_not_flagged() {
        let flagged = flagged_in_test_resolving(
            "TcpListener::bind(\"127.0.0.1:8080\");",
            &[("TcpListener::bind", associated("sample::TcpListener::bind"))],
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn connect_as_a_method_is_flagged() {
        let flagged = flagged_in_test("socket.connect(\"127.0.0.1:8080\");");

        assert_eq!(flagged, vec!["\"127.0.0.1:8080\""]);
    }

    #[test]
    fn connect_with_the_socket_as_an_argument_is_flagged() {
        let flagged = flagged_in_test("UdpSocket::connect(&socket, \"127.0.0.1:8080\");");

        assert_eq!(flagged, vec!["\"127.0.0.1:8080\""]);
    }

    #[test]
    fn diagnostic_has_rule_id_severity_and_span() {
        let source = "#[test]\nfn serves() {\n    TcpListener::bind(\"127.0.0.1:8080\");\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::mark(tree, "fn serves")
        });

        assert_diagnostic(&diagnostics[0])
            .has_rule_id("lint.fixed-test-port")
            .has_severity(Severity::Error)
            .has_span(LIBRARY, 44..60);
    }

    #[test]
    fn diagnostic_states_the_convention() {
        let source = "#[test]\nfn serves() {\n    TcpListener::bind(\"127.0.0.1:8080\");\n}\n";

        let diagnostics = run(source, &[], |tree| {
            test_decorations::mark(tree, "fn serves")
        });

        assert_eq!(diagnostics[0].message(), MESSAGE);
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
    fn every_opener_is_flagged() {
        let openers = [
            "std::net::tcp::TcpListener::bind",
            "std::net::tcp::TcpStream::connect",
            "std::net::udp::UdpSocket::bind",
            "std::net::udp::UdpSocket::connect",
            "tokio::net::tcp::listener::TcpListener::bind",
            "tokio::net::tcp::stream::TcpStream::connect",
            "tokio::net::udp::UdpSocket::bind",
            "tokio::net::udp::UdpSocket::connect",
        ];

        let flagged: Vec<&str> = openers
            .into_iter()
            .filter(|opener| {
                !flagged_in_test_resolving(
                    "Socket::open(\"127.0.0.1:8080\");",
                    &[("Socket::open", associated(opener))],
                )
                .is_empty()
            })
            .collect();

        assert_eq!(flagged, openers);
    }

    #[test]
    fn loopback_and_wildcard_addresses_are_flagged() {
        let addresses = [
            "127.0.0.1:8080",
            "127.0.0.2:8080",
            "localhost:8080",
            "LOCALHOST:8080",
            "0.0.0.0:8080",
            "[::1]:8080",
            "[::]:8080",
        ];
        let body: String = addresses
            .iter()
            .map(|address| format!("TcpListener::bind(\"{address}\");\n    "))
            .collect();

        let flagged = flagged_in_test(&body);

        let expected: Vec<String> = addresses
            .iter()
            .map(|address| format!("\"{address}\""))
            .collect();
        assert_eq!(flagged, expected);
    }

    #[test]
    fn parse_of_an_address_in_a_test_is_not_flagged() {
        let flagged = flagged_in_test_resolving(
            "let address = \"127.0.0.1:8080\".parse::<SocketAddr>();",
            &[(
                "parse",
                item(DefinitionKind::Method, "core::str::str::parse"),
            )],
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[test]
    fn port_that_is_not_a_number_is_not_flagged() {
        let flagged = flagged_in_test(
            "TcpListener::bind(\"localhost:http\");\n    TcpListener::bind(\"localhost:70000\");\n    TcpListener::bind(\"localhost\");",
        );

        assert_eq!(flagged, Vec::<String>::new());
    }

    #[cfg(feature = "plugin")]
    #[test]
    fn reads_returns_the_resolution_and_the_test_code() {
        use stiles_rust::decorations::{Target, TestCode};

        let reads = stiles_plugin::DeclaresRules::reads(&FixedTestPort);

        assert_eq!(
            reads,
            stiles_plugin::Reads::of::<Resolution>()
                .and::<Target>()
                .and::<TestCode>()
        );
    }

    #[test]
    fn trait_send() {
        fn assert_send<T: Send>() {}
        assert_send::<FixedTestPort>();
    }

    #[test]
    fn trait_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<FixedTestPort>();
    }

    #[test]
    fn trait_unpin() {
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<FixedTestPort>();
    }
}
