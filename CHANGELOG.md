<!-- markdownlint-disable-file MD024 -->

# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.2] - 2026-12-19

### Added

- `lint.discarded-error` reports a `Result` whose error a default value or `filter_map` discards ([#221])
- `lint.test-only-branch` reports a `cfg!` on `test` in shipped code, and a `#[cfg]` on `test` on a statement or an expression in a block ([#223])
- `lint.untyped-error` reports an error type that a caller cannot match on: `String`, `&str`, `()`, or `Box<dyn Error>` ([#219])
- `lint.conditional-assertion` reports an assertion in a test that stands inside a branch of an `if`, a `match`, or a `while let` ([#225])
- `lint.weak-assertion` reports an assertion in a test that checks only `is_ok`, `is_err`, `is_some`, or that a collection is not empty ([#224])
- `lint.cloning-getter` reports a getter that returns a clone of its field instead of a borrow ([#227])
- `lint.select-macro` reports a call of `tokio::select!`, `futures::select!`, or `futures::select_biased!` ([#229])
- `lint.unbounded-channel` reports a call that makes a channel without a bound, such as `tokio::sync::mpsc::unbounded_channel` or `std::sync::mpsc::channel` ([#228])
- `lint.env-mutation` reports a call to `std::env::set_var` or `std::env::remove_var`, which changes the environment that every thread of the process shares ([#231])
- `lint.regex-per-call` reports a `Regex` with a literal pattern that compiles each time its code runs, instead of once in a `static` ([#230])
- `lint.fixed-test-port` reports a fixed port on a loopback or wildcard address that a test binds or connects to ([#232])
- `lint.test-sleep` reports a call to `std::thread::sleep`, `tokio::time::sleep`, or `tokio::time::sleep_until` in test code, except a Tokio sleep in a test whose Tokio clock starts paused ([#233])

## [0.5.1] - 2026-12-17

### Fixed

- `lint.terminal-output` and `lint.pub-anyhow-result` spare the root of a binary whose `main` a macro declares ([#216])

## [0.5.0] - 2026-12-08

### Added

- `lint.single-variant-branch` reports a branch that one variant of an enum decides ([#160])
- `lint.external-type-in-port` accepts crates that a project names in `allowed-crates` ([#165])
- `lint.single-variant-branch` skips the enums that a project names in `non-exhaustive`, and its finding prints the path to name ([#171])
- `lint.doc-summary-period` attaches a fix that deletes the final period ([#178])
- `lint.function-scoped-import` attaches a fix that moves the import to the top of the module ([#178])
- `lint.unsorted-test` attaches a fix that sorts the tests of the module ([#178])
- `lint.derive-order` attaches a fix that writes the derives in the expected order ([#179])
- `lint.facade-bypass-import` attaches a fix that imports the path through the facade ([#179])
- `lint.inline-doc-link` attaches a fix that turns the inline link into a reference link ([#179])
- `lint.unprefixed-submodule-path` attaches a fix that inserts `self::` before the submodule ([#179])

### Changed

- The rules build against stiles 0.5.0 from crates.io. The prebuilt rules need plugin ABI 0.10 ([#159])
- `lint.single-variant-branch` no longer reports a let-else in test code whose `else` panics ([#161])
- The rules build against stiles 0.6.0 from crates.io. The prebuilt rules need plugin ABI 0.11 ([#166])
- Each rule declares the decorations it reads, so stiles computes only those ([#170])
- The rules build against stiles 0.7.0 from crates.io. The prebuilt rules need plugin ABI 0.12 ([#170])
- The rules build against stiles 0.7.1 from crates.io. The prebuilt rules need plugin ABI 0.12 ([#171])
- The rules build against stiles 0.8.0 from crates.io. The prebuilt rules need plugin ABI 0.12 ([#173])
- The rules build against stiles 0.9.0 from crates.io. The prebuilt rules need plugin ABI 0.12 ([#174])
- The rules that spare test code, binaries, examples, and build scripts read the `TestCode` and `Target` decorations instead of guessing from attributes and file paths ([#174])
- `lint.external-type-in-port` follows glob imports and re-exports to the crate that defines a type ([#176])
- `lint.facade-bypass-import` knows the crate of a path through a rename, an `extern crate` alias, or a glob import ([#176])
- `lint.io-in-pure-function` follows glob imports, renames, and re-exports to the I/O it reaches ([#176])
- `lint.open-vocabulary` follows glob imports, renames, and re-exports to the type they name ([#176])
- `lint.single-variant-branch` tells an imported variant from a struct in a pattern ([#176])
- `lint.terminal-output` follows glob imports, renames, and re-exports to the standard library ([#176])

### Removed

- `lint.if-let-with-else` no longer exists, `lint.single-variant-branch` replaces it ([#160])
- `lint.matches-macro` no longer exists, `lint.single-variant-branch` replaces it ([#160])
- `lint.em-dash-aside` no longer exists, so an em dash in a comment is no longer a finding ([#168])

### Fixed

- `lint.repeated-primitive-params` skips the methods of a trait impl, whose signature the trait owns ([#156])
- `lint.derive-order` no longer reports a derive list that ends in a trailing comma ([#162])
- `lint.missing-examples-doc` no longer reports an item that no other crate can name ([#166])
- `lint.single-variant-branch` no longer reports `Some`, `Ok`, or `Err` around a struct pattern that binds every field ([#171])
- `lint.unprefixed-submodule-path` no longer reports a `use` path in a crate of the edition 2015 ([#179])

## [0.4.0] - 2026-11-06

### Added

- The `stiles-aonyx-rules` crate re-exports every rule, so its docs show all of them in one place ([#130])
- The docs of every rule show code that the rule reports and its fix ([#131])

### Changed

- The rules build against stiles 0.4.0 from crates.io. The prebuilt rules need plugin ABI 0.8 ([#143])

### Fixed

- A rule builds as a plain library when its `plugin` feature is off ([#130])

## [0.3.0] - 2026-11-04

### Changed

- `lint.pub-field` skips a struct under `#[repr(C)]` or `#[stabby::stabby]`, whose fields a loader reads at the offsets its layout fixes ([#110])
- `lint.bool-param` skips the fields of a struct that derives clap's `Parser` or `Args`, or serde's `Serialize` or `Deserialize`, whose format fixes each field's type ([#112])
- `lint.repeated-primitive-params` skips a function under a `bon` `#[builder]` without a `start_fn` name, whose callers name each argument ([#111])
- The rules build against stiles 0.3.0 from crates.io. The prebuilt rules need plugin ABI 0.7 ([#116])

## [0.2.0] - 2026-10-29

### Changed

- The rules build against stiles 0.1.0 from crates.io. The prebuilt rules need plugin ABI 0.6 ([#106])
- Every rule reports its findings as errors, so a project that adopts this release fails `stiles check` on any finding ([#107])

## [0.1.0] - 2026-10-28

### Changed

- The rules build against stiles, the new name of whisker, and load into stiles only ([#103])

## [0.1.0-rc.4] - 2026-10-28

### Added

- `lint.doc-summary-period` reports a doc summary that ends with a period
- `lint.doc-summary-person` reports a function summary that does not open
  with a third-person verb
- `lint.outer-module-doc` reports a doc comment on a `mod foo;` declaration
- `lint.open-vocabulary` reports a catch-all variant such as `Other(String)`,
  and a variant or public field that holds anything
- `lint.error-enum-shape` reports an error enum that breaks the typed-error
  shape
- `lint.pub-anyhow-result` reports a public function whose error type is
  `anyhow::Error`
- `lint.external-type-in-port` reports a method of a `pub trait` that names a
  type from an external crate
- `lint.multi-param-constructor` reports a constructor that takes two or more
  positional parameters
- `lint.io-in-pure-function` reports I/O inside a function such as `new`,
  `from_str`, or `parse`
- `lint.terminal-output` reports `println!` and its kin, `stdout()`, and
  `std::process::exit` outside `main.rs`, build scripts, and tests
- `lint.unprefixed-submodule-path` reports a path into a submodule without
  `self::`
- `lint.facade-bypass-import` reports an import that goes around a facade
  crate
- `lint.multi-assert-test` reports a test that makes more than one assertion
- `lint.unseparated-test-body` reports a test body of three or more statements
  without a blank line
- `lint.unsorted-test` reports a test function that is out of byte order in
  its module

### Changed

- `lint.matches-macro` asks for a `match` that carries the branch when
  `matches!` is a condition
- The rules load into whisker 0.1.0-rc.5 and no other release, at plugin ABI
  0.5

## [0.1.0-rc.3] - 2026-09-08

### Added

- `lint.repeated-primitive-params` and `lint.bool-param` read the
  `boundary-attributes` option, and both skip a signature that a caller
  outside Rust fixes

### Changed

- `lint.bool-param` skips an `extern` signature, and it reports a `bool` on a
  trait method declaration
- `lint.split-binding` reports a binding only when the second binding
  transforms the first
- The rules load into whisker 0.1.0-rc.4 and no other release, at plugin
  protocol 4

## [0.1.0-rc.2] - 2026-09-04

### Added

- Every rule declares its name, so a project on whisker 0.1.0-rc.3 can run a
  subset of the rules

## [0.1.0-rc.1] - 2026-09-02

### Added

- Each release carries prebuilt archives of the rules for whisker
  0.1.0-rc.1, named for the commit and the ABI tag of whisker

[0.1.0-rc.4]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/v0.1.0-rc.4
[0.1.0-rc.3]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/v0.1.0-rc.3
[0.1.0-rc.2]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/v0.1.0-rc.2
[0.1.0-rc.1]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/v0.1.0-rc.1
[0.1.0]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/stiles-aonyx-rules@0.1.0
[#103]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/103
[0.2.0]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/stiles-aonyx-rules@0.2.0
[#106]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/106
[#107]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/107
[0.3.0]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/stiles-aonyx-rules@0.3.0
[#110]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/110
[#112]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/112
[#111]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/111
[#116]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/116
[0.4.0]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/stiles-aonyx-rules@0.4.0
[#130]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/130
[#131]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/131
[#143]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/143
[0.5.0]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/stiles-aonyx-rules@0.5.0
[#160]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/160
[#165]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/165
[#171]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/171
[#178]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/178
[#179]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/179
[#159]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/159
[#161]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/161
[#166]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/166
[#170]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/170
[#173]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/173
[#174]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/174
[#176]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/176
[#168]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/168
[#156]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/156
[#162]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/162
[0.5.1]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/stiles-aonyx-rules@0.5.1
[#216]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/216
[0.5.2]: https://github.com/aonyx-ai/stiles-aonyx-rules/releases/tag/stiles-aonyx-rules@0.5.2
[#221]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/221
[#223]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/223
[#219]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/219
[#225]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/225
[#224]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/224
[#227]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/227
[#229]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/229
[#228]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/228
[#231]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/231
[#230]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/230
[#232]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/232
[#233]: https://github.com/aonyx-ai/stiles-aonyx-rules/pull/233
