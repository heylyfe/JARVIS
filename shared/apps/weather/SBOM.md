# Weather dependency SBOM

Every package in `Cargo.lock`, from `cargo metadata --locked --format-version 1`. This includes build-time, test-only and other-platform packages that are not in the Windows program. Checksums are in `Cargo.lock`. This is an inventory, not a security audit or legal approval.

## This repository

| Package | Version | Declared licence | Path |
|---|---|---|---|
| `design-tokens` | 0.1.0 | Undeclared | `crates/design-tokens` |
| `weather` | 0.1.0 | MIT OR Apache-2.0 | `apps/weather` |

## Third party

Where a licence offers a choice, a permissive option is available. Keep the upstream notices when distributing.

| Package | Version | Licence | Source |
|---|---|---|---|
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | https://github.com/dtolnay/itoa |
| `memchr` | 2.8.4 | Unlicense OR MIT | https://github.com/BurntSushi/memchr |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | https://github.com/dtolnay/proc-macro2 |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | https://github.com/dtolnay/quote |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| `serde_core` | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| `serde_derive` | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs/json |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | https://github.com/dtolnay/unicode-ident |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| `zmij` | 1.0.23 | MIT | https://github.com/dtolnay/zmij |
