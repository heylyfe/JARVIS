# syntax-highlight

Small, lexer-only code highlighter for LyfeOS code, config and log views. It splits text
into scoped spans (`comment`, `keyword`, `function`, `variable`, `type`, `string`, `number`,
`constant`, `operator`, `macro`, `property`, `heading`, `link`) whose colours come from
`themes.<theme>.syntax` in the shared [design tokens](../../docs/design/syntax-colours.md).

Languages: Rust, JSON/JSONC, TOML, POSIX shell, PowerShell, Markdown (fenced code blocks in those
languages are highlighted too).

```rust
use syntax_highlight::{highlight, to_ansi, Language};
let spans = highlight(Language::Rust, src);
print!("{}", to_ansi(src, &spans, "dark")?);
```

Try it in a terminal (respects `NO_COLOR`):

```sh
cargo run --example hl -- src/lib.rs            # dark theme
cargo run --example hl -- --light ../../README.md
```

## Design

- Hand-written lexers, no grammars or regex; one linear pass per file. Unclosed strings and
  comments run to the end of the input instead of failing.
- Spans always cover the whole input, sit on UTF-8 boundaries, and never panic (tested on every
  prefix of tricky inputs and on 200 KB pathological lines).
- `to_ansi` replaces control characters (ESC, BEL, C1) so printing a file cannot inject terminal
  escape sequences. `to_html` escapes `& < > " '`.
- Scope guesses are lexical, not semantic: in Rust, `Capitalised` names are types, `ALL_CAPS`
  names are constants, a name before `(` is a function, after `.` a field. Good enough for a
  viewer; not a compiler.

## Serialization and dependencies

The default build has no Serde dependency. The optional `serde` feature derives `Serialize` and
`Deserialize` for the existing `Language`, `Scope`, and `Span` types so a worker can return the
shared span model without defining a duplicate wire format.

Runtime rendering uses only the in-repo `design-tokens` crate (which uses `serde_json`, MIT OR
Apache-2.0); the optional serialization feature uses `serde` with `derive`, MIT OR Apache-2.0. No
upstream code copied; no GPL. `syntect`, `tree-sitter` and `inkjet` were not used because they add
grammar data and build cost a viewer does not need.
