# Boa 0.22.0 with Lodestone's patches

**Not used since 2026-12-22** (D21 in `docs/DECISIONS.md`): `lode-js` runs on
`third_party/javascript-lodestone`. This copy goes on 2027-01-05.

Three crates of [Boa](https://github.com/boa-dev/boa) (`boa_ast`, `boa_engine`, `boa_parser`;
Unlicense OR MIT, see the licence files here), copied from their crates.io 0.22.0 packages. The
root `Cargo.toml` and `fuzz/Cargo.toml` used them through `[patch.crates-io]`. The other `boa_*`
crates come from crates.io. Why they are here: `docs/DECISIONS.md`, D20.

Left out of the packages: benchmarks, integration tests, dev-dependencies and lock files. The
sources are not formatted or linted by this repository, so that a diff against upstream shows
only the patches:

```sh
for c in boa_ast boa_engine boa_parser; do
  curl -sSL https://static.crates.io/crates/$c/$c-0.22.0.crate | tar xz -C /tmp
  diff -ru /tmp/$c-0.22.0/src third_party/boa/$c/src
done
```

## Patches

Each one is marked `Lodestone patch` in the source and has a test in
`crates/lode-js/tests/engine_regressions.rs`. They are meant for upstream; drop one when a Boa release
has it.

| Where | What | Why |
|---|---|---|
| `boa_ast/src/scope.rs` | A scope finds a binding by a name hash, with a table past 12 bindings | Every identifier scanned every enclosing scope: quadratic for minified bundles, 40 percent of the parse time over the live corpus |
| `boa_ast/src/operations/mod.rs` | `VarScopedDeclaration` borrows | Every function declaration and `var` initializer was cloned, bodies included, several times per enclosing function |
| `boa_ast/src/operations/mod.rs`, `boa_parser` arrow functions | A function body is checked for `{a = 1}` once | Each enclosing function walked all nested bodies again |
| `boa_parser/src/parser/expression/primary/mod.rs` | A parenthesized expression is moved | It was cloned at every level of parentheses |
| `boa_ast/src/{scope,scope_analyzer}.rs` | `this` in an arrow function inside an arrow function is the `this` of the method around both | It was the global object unless a variable of the method was captured too |
| `boa_parser/src/lexer/identifier.rs` | ASCII identifiers without a Unicode table | Speed |
| `boa_parser/src/lexer/identifier.rs`, `parser/statement/{mod,switch/mod,declaration/mod,declaration/lexical}.rs` | `using` is a declaration only before a name on the same line, and not directly in a `case` | It was reserved everywhere, so a script with a variable of that name did not parse; jQuery UI has one. The declaration itself parses but never disposes, as upstream |
| `boa_engine/src/builtins/regexp/mod.rs` | Compiled patterns are shared and remembered, a Latin-1 subject is widened once, `y` is anchored | `exec` cloned the compiled pattern and copied the whole subject each time, and a sticky search ran to the end of the string: `split` with a regular expression was quadratic (32 s on svt.se) |
| `boa_engine/src/builtins/{array_buffer,array,error}`, `object/builtins/jspromise.rs` | `ArrayBuffer.prototype.transfer`, `transferToFixedLength` and `detached`, `Array.fromAsync` and `Error.isError` are always there; `transfer` keeps the size limit of buffers | Behind Boa's `experimental` feature, which also has proposals. Pages use them (Merriam-Webster's Vue bundle) |
| `boa_engine/src/builtins/regexp/mod.rs`, `context/mod.rs` | `RegExp.$1` to `$9`, `input`, `lastMatch`, `lastParen`, `leftContext` and `rightContext` | Missing upstream; 8 of the 50 live pages read `RegExp.$1`. The last match belongs to the context, so it does not leak between origins on one thread. `Context::unrecorded_regexp_exec` is `exec` for the scripts of `lode-js`, which must not change what the page reads |
| `boa_engine/src/native_function/mod.rs`, `vm/mod.rs` | `Function.prototype.call` and `apply` replace themselves with their target on the VM stack | Each `call` was a run loop inside a run loop; a webpack bundle starts every module with one, nested as deep as its imports |
| `boa_engine/src/vm/{mod,runtime_limits}.rs`, `object/operations.rs`, `builtins/{eval,generator,json}`, `module/source.rs` | `native_recursion_limit`: calls from native code have a limit of their own, and all of them count | One limit for the sum meant 128 nested callbacks or 256 plain calls, though only the first use the native stack. Generators, `eval` and native functions that call native functions did not count |
| `boa_engine/src/error/mod.rs`, `builtins/async_generator/mod.rs` | A runtime limit inside a step that "cannot fail" stays that limit | It became an engine panic, and in an async generator a Rust one |
| `boa_engine/src/builtins/error/mod.rs` | `Error.captureStackTrace` and a `stackTraceLimit` that is only kept | Missing upstream; 19 of the 50 live pages use it, some without a check |

## Changing it

Keep a patch small and marked, add its row and its test, and run test262
(`tests/conformance/test262.py`; CI does). A new Boa version replaces the whole directory:
copy the packages again and reapply what upstream does not have.
