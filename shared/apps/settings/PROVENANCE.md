# Source and integration provenance

This branch starts from `origin/main` at `d763fa2404cab2233431017c0d5bc91ebe3263ee`. `main` contains none of the referenced Rust crates, so this independent PR carries minimal source snapshots rather than stacking on or updating another pull request.

| Source | Upstream commit | Treatment in this PR |
| --- | --- | --- |
| Settings core, draft PR #33 | `93e52659f98ccfb835c4a3b19608a3307da4e1e3` | Cherry-picked unchanged as `a12ffea`, then extended with string lists, real providers, and the per-user backend. PR #33 and its branch are not modified. |
| Design tokens, draft PR #18 | `af1105cef96996c75ed9f2e6cdee05fbd063550f` | Cherry-picked unchanged as `cb9efde`; Settings uses a direct path dependency on this crate. PR #18 is not modified. |
| Clipboard config, draft PR #22 | `17ce9ff657dd12b5ec37dbdd26d0c16d4cdb3baa` | Extracted only `HistoryConfig` fields/defaults/validation/exclusions/normalization and the fixed Ctrl+Alt+V default into `crates/clipboard-config`. The 12,000-line UI/capture/crypto app is not copied. PR #22 is not modified. |

The Clipboard extraction is intentional technical debt: `clipboard-history` should consume `clipboard-config` during integration so the two crates cannot drift. Non-default hotkeys have no effect in PR #22 until that integration registers the normalized value.

The design-token snapshot declares no license in its existing manifest. This PR does not unilaterally relicense it; external redistribution remains blocked until the owner declares the intended license. No GPL-family dependency was found in the Settings Cargo metadata audit.

## Snapshot check limitations

The unchanged design-token snapshot passes all 17 tests. Its standalone `cargo fmt --check` reports formatting-only differences under the current rustfmt, and standalone Clippy with `-D warnings` reports the pre-existing `should_implement_trait` warning for `TokenSet::from_str`. This PR leaves that other PR's source unchanged rather than mixing formatting or API cleanup into Settings. Settings and `clipboard-config` pass their own formatting, test, Clippy, and MSVC checks.
