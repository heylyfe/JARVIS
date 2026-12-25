# Network diagnostics dependency SBOM

Generated from `cargo metadata --manifest-path apps/network/Cargo.toml --format-version 1` and `cargo tree --manifest-path apps/network/Cargo.toml --target all`. Exact versions and checksums are recorded in `Cargo.lock`. This is a dependency/license-metadata inventory, not a source security audit, legal approval, advisory scan, or Windows runtime result.

## First-party packages

Undeclared license metadata is not a grant of redistribution rights. These pre-existing manifest omissions must be resolved before binary redistribution.

| Package | Exact version | Declared license | Path |
|---|---:|---|---|
| `network-diagnostics` | 0.1.0 | Undeclared | `apps/network` |
| `design-tokens` | 0.1.0 | Undeclared | `crates/design-tokens` |

The Network window reuses the first-party `design-tokens::ui::win32` helpers for the shared theme, metrics, controls, icon, DPI, and message loop. No UI framework or upstream application code is copied.

## Third-party packages

Where a license offers a choice, a permissive option is available; this inventory does not choose on the owner's behalf. Retain the applicable upstream notices and license texts when redistributing. Architecture-specific `windows_*` packages are selected only for their matching targets.

| Package | Exact version | Declared license | Activated scope | Upstream |
|---|---:|---|---|---|
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | Windows window graph | [dtolnay/itoa](https://github.com/dtolnay/itoa) |
| `memchr` | 2.8.4 | Unlicense OR MIT | Windows window graph | [BurntSushi/memchr](https://github.com/BurntSushi/memchr) |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | Build support | [dtolnay/proc-macro2](https://github.com/dtolnay/proc-macro2) |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | Build support | [dtolnay/quote](https://github.com/dtolnay/quote) |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | Windows window graph | [serde-rs/serde](https://github.com/serde-rs/serde) |
| `serde_core` | 1.0.230 | MIT OR Apache-2.0 | Windows window graph | [serde-rs/serde](https://github.com/serde-rs/serde) |
| `serde_derive` | 1.0.230 | MIT OR Apache-2.0 | Windows window build support | [serde-rs/serde](https://github.com/serde-rs/serde) |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | Windows window graph; embedded design-token parsing | [serde-rs/json](https://github.com/serde-rs/json) |
| `syn` | 2.0.119 | MIT OR Apache-2.0 | Windows diagnostics build support | [dtolnay/syn](https://github.com/dtolnay/syn) |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | Windows window build support | [dtolnay/syn](https://github.com/dtolnay/syn) |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | Build-only proc-macro graph | [dtolnay/unicode-ident](https://github.com/dtolnay/unicode-ident) |
| `windows` | 0.58.0 | MIT OR Apache-2.0 | Windows diagnostics | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows-core` | 0.58.0 | MIT OR Apache-2.0 | Windows diagnostics | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows-implement` | 0.58.0 | MIT OR Apache-2.0 | Windows diagnostics build support | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows-interface` | 0.58.0 | MIT OR Apache-2.0 | Windows diagnostics build support | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | Windows window graph | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows-result` | 0.2.0 | MIT OR Apache-2.0 | Windows diagnostics | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows-strings` | 0.1.0 | MIT OR Apache-2.0 | Windows diagnostics | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | Windows window and shared UI | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows-targets` | 0.52.6 | MIT OR Apache-2.0 | Windows diagnostics target support | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows_aarch64_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | Matching target only | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows_aarch64_msvc` | 0.52.6 | MIT OR Apache-2.0 | Matching target only | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows_i686_gnu` | 0.52.6 | MIT OR Apache-2.0 | Matching target only | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows_i686_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | Matching target only | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows_i686_msvc` | 0.52.6 | MIT OR Apache-2.0 | Matching target only | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows_x86_64_gnu` | 0.52.6 | MIT OR Apache-2.0 | Matching target only | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows_x86_64_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | Matching target only | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `windows_x86_64_msvc` | 0.52.6 | MIT OR Apache-2.0 | Matching target only | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| `zmij` | 1.0.23 | MIT | Windows window graph; float formatting for `serde_json` | [dtolnay/zmij](https://github.com/dtolnay/zmij) |

No GPL, LGPL, AGPL, or SSPL license expression appears in the activated package metadata. The Unicode-3.0 obligation is confined to the recorded build-only proc-macro graph. Crates are not vendored and no binaries are committed. Setup currently copies the executable, not third-party notice texts; include the applicable notices in any distributed pack. Run a Rust security-advisory scan and complete source/notice review before release; no advisory-scan result is claimed here.

Reproduce with:

```sh
cargo metadata --locked --manifest-path apps/network/Cargo.toml --format-version 1
cargo tree --locked --manifest-path apps/network/Cargo.toml --target all
cargo tree --locked --manifest-path apps/network/Cargo.toml --target x86_64-pc-windows-msvc --edges normal
```
