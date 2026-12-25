# Dependency audit

Generated from `cargo metadata --format-version 1 --locked` in `apps/settings`. Versions are pinned by `Cargo.lock`. No package reported a GPL, LGPL, AGPL, or SSPL license expression.

| Package | Version | Declared license | Rust MSRV | Scope |
| --- | --- | --- | --- | --- |
| settings | 0.1.0 | MIT | 1.75 | Root crate |
| clipboard-config | 0.1.0 | MIT | 1.75 | Internal path dependency |
| design-tokens | 0.1.0 | **Undeclared** | Unspecified | Internal path dependency; redistribution blocker |
| screenshot-config | 0.1.0 | MIT | 1.75 | Direct internal path dependency for Screenshot preferences |
| serde | 1.0.230 | MIT OR Apache-2.0 | 1.71 | Direct |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | 1.71 | Direct and design-token dependency |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | 1.71 | Transitive |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | 1.71 | Transitive |
| itoa | 1.0.19 | MIT OR Apache-2.0 | 1.68 | Transitive |
| memchr | 2.8.4 | Unlicense OR MIT | 1.61 | Transitive |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | 1.71 | Transitive |
| quote | 1.0.47 | MIT OR Apache-2.0 | 1.71 | Transitive |
| syn | 3.0.10 | MIT OR Apache-2.0 | 1.71 | Transitive |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | 1.71 | Transitive |
| zmij | 1.0.23 | MIT | 1.71 | Transitive |

The Settings window (`apps/settings/app`) also uses [`ureq`](https://github.com/algesten/ureq) 2.12.1 (MIT OR Apache-2.0), unmodified and without TLS, to ask engines on 127.0.0.1 for their models.

Audit commands:

```text
cd apps/settings
cargo metadata --format-version 1 --locked | jq -r '.packages[] | [.name, .version, (.license // "UNDECLARED"), (.rust_version // "unspecified")] | @tsv'
cargo metadata --format-version 1 --locked | jq -r '.packages[] | select((.license // "") | test("GPL|AGPL|LGPL|SSPL"; "i")) | [.name,.version,.license] | @tsv'
```

The second command produced no output. This is a metadata audit, not legal advice or a physical Windows compatibility result.
