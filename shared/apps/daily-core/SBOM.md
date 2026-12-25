# Daily core dependency SBOM

Generated from `cargo metadata --locked --format-version 1` and separate `cargo tree --locked --target all --edges normal,build,dev` graphs, with Linux and Windows runtime graphs used to label target scope. Exact versions and registry checksums are pinned in `Cargo.lock`. Every registry row records the `.cargo_vcs_info.json` source revision supplied by the downloaded crate. This is a dependency/license-metadata inventory, not a source security audit, legal approval, advisory scan, or Windows compatibility result.

Scope labels describe the current default-feature graph. **Normal graph** identifies ordinary/target dependencies (including their proc-macro crates), **build support** is added by the normal+build graph, and **dev-test only** is added only when dev edges are included. **Feature-normal** means the package enters the normal graph only with the optional `notepad-inbox` feature, which Notes enables and Calculator, Clock, Calendar, and Launcher do not. **Inactive lock entry** means the package is locked but absent from the combined normal+build+dev graph; it is recorded separately rather than implied to be shipped. Target-specific rows can require review even when the current host does not compile them.

## First-party path graph

Undeclared license metadata is not a grant of redistribution rights. Paths are relative to the repository root.

| Package | Version | Declared license | Scope | Path |
|---|---:|---|---|---|
| `clipboard-config` | 0.1.0 | MIT | normal graph Linux/Windows | `crates/clipboard-config` |
| `daily-core` | 0.1.0 | Undeclared | normal graph Linux/Windows | `apps/daily-core` |
| `design-tokens` | 0.1.0 | Undeclared | normal graph Linux/Windows | `crates/design-tokens` |
| `notepad` | 0.1.0 | Undeclared | dev-test only; feature-normal | `apps/notepad` |
| `notifications-core` | 0.1.0 | Undeclared | normal graph Linux/Windows | `apps/notifications` |
| `resource-engine` | 0.1.0 | Undeclared | normal graph Linux/Windows | `apps/resource-engine` |
| `screenshot-config` | 0.1.0 | MIT | normal graph Linux/Windows | `crates/screenshot-config` |
| `session` | 0.1.0 | MIT OR Apache-2.0 | normal graph Windows | `apps/session` |
| `settings` | 0.1.0 | MIT | normal graph Linux/Windows | `apps/settings` |
| `setup-launcher` | 0.1.0 | MIT | normal graph Windows | `apps/setup/launcher` |
| `syntax-highlight` | 0.1.0 | Undeclared | dev-test only; feature-normal | `crates/syntax-highlight` |

## Third-party activated and inactive lock packages

For dual/multi-licensed packages, the distribution may choose a listed permissive option; this inventory does not choose a license on the owner's behalf. Upstream notices and license texts must be retained when redistributing the corresponding packages.

| Package | Version | Declared license | Scope | Upstream and exact source revision |
|---|---:|---|---|---|
| `aho-corasick` | 1.1.5 | Unlicense OR MIT | dev-test only; feature-normal | [upstream](https://github.com/BurntSushi/aho-corasick); `5178060ce73d91938f8582d0360e3be031380440` |
| `android_system_properties` | 0.1.7 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/nical/android_system_properties); `1b32e5e5e1e0449438ed4cbc3f8a1418ad17c07c` |
| `arrayvec` | 0.7.9 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/bluss/arrayvec); `f1a57539648565150cace9873f86240a7186aa0e` |
| `autocfg` | 1.5.2 | Apache-2.0 OR MIT | build support, target-all | [upstream](https://github.com/cuviper/autocfg); `f6fab9e9151633c787c03d2ad36f27260efd74a8` |
| `borsh` | 1.9.0 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/near/borsh-rs); `ebb66bd6b1ff60fa480ad8b945fb4222016af2c8` |
| `borsh-derive` | 1.9.0 | Apache-2.0 | inactive lock entry | [upstream](https://github.com/near/borsh-rs); `ebb66bd6b1ff60fa480ad8b945fb4222016af2c8` |
| `bumpalo` | 3.20.4 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/fitzgen/bumpalo); `9b301879f9c53ea2403d474187668fc1a46f3a1c` |
| `bytes` | 1.12.2 | MIT | inactive lock entry | [upstream](https://github.com/tokio-rs/bytes); `67edc2b999d669eb4f471aff576e213dbcb58871` |
| `cc` | 1.15.0 | MIT OR Apache-2.0 | build support, target-all | [upstream](https://github.com/rust-lang/cc-rs); `9eb04d23fd1289713d97ec204460b193c40e68de` |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/rust-lang/cfg-if); `8b0a2b0fc1fa3b3741b9e72895f390cf499fe36f` |
| `cfg_aliases` | 0.2.2 | MIT | inactive lock entry | [upstream](https://github.com/katharostech/cfg_aliases); `e069ce61e00fee423ac1dbe6a897f228f1774716` |
| `chrono` | 0.4.46 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/chronotope/chrono); `99a1d562396591b6b6785c976a902596aa1a0d27` |
| `chrono-tz` | 0.10.4 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/chronotope/chrono-tz); `e15d1f308a1ac2fdf3f1bf19c325dc202d418081` |
| `core-foundation-sys` | 0.8.7 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/servo/core-foundation-rs); `652bab0a62d87df8a974ffad2ad9f7be218a8b56` |
| `equivalent` | 1.0.3 | Apache-2.0 OR MIT | inactive lock entry | [upstream](https://github.com/indexmap-rs/equivalent); `4ee88130bd4ab3229e785533da2af641be22deac` |
| `find-msvc-tools` | 0.1.18 | MIT OR Apache-2.0 | build support, target-all | [upstream](https://github.com/rust-lang/cc-rs); `5935be10609d2bbd2ad19da8d7bea6efffd12e32` |
| `futures-core` | 0.3.34 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/rust-lang/futures-rs); `705e6b5c0f06535b1aac1cb1989a172b3d45be8c` |
| `futures-task` | 0.3.34 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/rust-lang/futures-rs); `705e6b5c0f06535b1aac1cb1989a172b3d45be8c` |
| `futures-util` | 0.3.34 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/rust-lang/futures-rs); `705e6b5c0f06535b1aac1cb1989a172b3d45be8c` |
| `getrandom` | 0.2.17 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-random/getrandom); `b625985d852600a3eeb68556811e59e7c9a6a098` |
| `getrandom` | 0.3.4 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-random/getrandom); `38e4ad38309a85b56eef4fc759535ccfc322ba9a` |
| `hashbrown` | 0.17.2 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-lang/hashbrown); `838464314d0fac9e797c9dc1da99e5a4c07c54ae` |
| `iana-time-zone` | 0.1.65 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/strawlab/iana-time-zone); `3726968181ae67d95c8de2f750a95b9c703ae4c8` |
| `iana-time-zone-haiku` | 0.1.2 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/strawlab/iana-time-zone); `668ef37a89162b7d24fb1cf8ee90054a8a2f3ad9` |
| `indexmap` | 2.15.0 | Apache-2.0 OR MIT | inactive lock entry | [upstream](https://github.com/indexmap-rs/indexmap); `ddc939061a3edc33f5e4d55645b0385631e81dcd` |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/dtolnay/itoa); `9339ca99a43c550b5ee36e2afe524d1c90413461` |
| `js-sys` | 0.3.107 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/js-sys); `c93b8ae848d4d9e6beaeaf9516e18a7cadd818a2` |
| `libc` | 0.2.192 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/rust-lang/libc); `898887761a5cc756e40aedf055397feb7a77adce` |
| `log` | 0.4.35 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/rust-lang/log); `a46450ba763280c29d35b53aa8ad0ff1fc1d78d0` |
| `memchr` | 2.8.4 | Unlicense OR MIT | normal graph Linux/Windows | [upstream](https://github.com/BurntSushi/memchr); `9a179612d1a534ccd33546b9b21b44cc4ab3dfa6` |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/rust-num/num-traits); `7ec3d41d39b28190ec1d42db38021107b3951f3a` |
| `once_cell` | 1.21.4 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/matklad/once_cell); `80fe900b21f6d76c1a2ed74d3343e8a3a88c46d0` |
| `phf` | 0.12.1 | MIT | normal graph Linux/Windows | [upstream](https://github.com/rust-phf/rust-phf); `03a930696231da01005e762425841f91587b3e04` |
| `phf_shared` | 0.12.1 | MIT | normal graph Linux/Windows | [upstream](https://github.com/rust-phf/rust-phf); `03a930696231da01005e762425841f91587b3e04` |
| `pin-project-lite` | 0.2.19 | Apache-2.0 OR MIT | normal graph other target | [upstream](https://github.com/taiki-e/pin-project-lite); `84b4841c36fc562b54b8c4be8f31d741cf20dc83` |
| `ppv-lite86` | 0.2.21 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/cryptocorrosion/cryptocorrosion); `000a6cd6bbcb0b091381dc5f8fe6d6efa480b818` |
| `proc-macro-crate` | 3.5.0 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/bkchr/proc-macro-crate); `8f3d8b04539f732e09c07907f138a248c8d0eed9` |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/dtolnay/proc-macro2); `ed8a5497669cd63db33bf24646f261b012bbbc4a` |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/dtolnay/quote); `723dcb47d3f0ddc896e17287c8a8d3f2ea2317d5` |
| `r-efi` | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | inactive lock entry | [upstream](https://github.com/r-efi/r-efi); `97b55bed1c2c91dcbf787674849f05337ff80b33` |
| `rand` | 0.8.8 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-random/rand); `572d3b0c176085c485b8fa7818a04b769097bd72` |
| `rand` | 0.9.5 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-random/rand); `3474ec047279e5de32676c50154ff7d76d12a94e` |
| `rand_chacha` | 0.3.1 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-random/rand); `98a0339f99ecfe0467b2829c329bd8b7525a1c21` |
| `rand_chacha` | 0.9.0 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-random/rand); `96f8df65ee6b4368d91a006f9c5b4a8050abae49` |
| `rand_core` | 0.6.4 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-random/rand); `89a1336b934c68ddce548127c6f8afd910b35a18` |
| `rand_core` | 0.9.5 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/rust-random/rand); `a34dab266970cd0986ecbefe6b5b7afa619234f4` |
| `regex` | 1.13.2 | MIT OR Apache-2.0 | dev-test only; feature-normal | [upstream](https://github.com/rust-lang/regex); `4226f214c56e584304520adb9080bcc4c792390e` |
| `regex-automata` | 0.4.19 | MIT OR Apache-2.0 | dev-test only; feature-normal | [upstream](https://github.com/rust-lang/regex); `4226f214c56e584304520adb9080bcc4c792390e` |
| `regex-syntax` | 0.8.12 | MIT OR Apache-2.0 | dev-test only; feature-normal | [upstream](https://github.com/rust-lang/regex); `4226f214c56e584304520adb9080bcc4c792390e` |
| `rust_decimal` | 1.43.0 | MIT | normal graph Linux/Windows | [upstream](https://github.com/paupino/rust-decimal); `8592462ca2d928ea46e6358e530a5c7d4b38f7d6` |
| `rustversion` | 1.0.23 | MIT OR Apache-2.0 | build support, target-all | [upstream](https://github.com/dtolnay/rustversion); `3a7c76605450b9a7299c6502a421909de9126a59` |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/serde-rs/serde); `0233d417233589e5429d6235cacdb93d738d543a` |
| `serde_core` | 1.0.230 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/serde-rs/serde); `0233d417233589e5429d6235cacdb93d738d543a` |
| `serde_derive` | 1.0.230 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/serde-rs/serde); `0233d417233589e5429d6235cacdb93d738d543a` |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/serde-rs/json); `fb0e0849a5f39efdf2847519d762fd130ec9f290` |
| `shlex` | 2.0.1 | MIT OR Apache-2.0 | build support, target-all | [upstream](https://github.com/comex/rust-shlex); `e82b1411beb7c92871c2c078c9ab415bbcf207ef` |
| `siphasher` | 1.0.5 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/jedisct1/rust-siphash); `83bbc84706053027065cc464de8fd4e17d20637a` |
| `slab` | 0.4.12 | MIT | normal graph other target | [upstream](https://github.com/tokio-rs/slab); `a1e4346070a48c936d808de75191dee5d01e433c` |
| `syn` | 2.0.119 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/dtolnay/syn); `3295f9e9841785ac88a5e558c884854d5fb7d67f` |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | normal graph Linux/Windows | [upstream](https://github.com/dtolnay/syn); `97ec37dda8a893a460066da694fd1eb7cb30538a` |
| `toml_datetime` | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/toml-rs/toml); `563cb1a5d133e39d1008d4d4148ef35d3bba379f` |
| `toml_edit` | 0.25.22+spec-1.1.0 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/toml-rs/toml); `4e78d0dd506df435fd16f08224f5d4d746c79b25` |
| `toml_parser` | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | inactive lock entry | [upstream](https://github.com/toml-rs/toml); `23bd8f1290ba88362568a322c21725986a67d37e` |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | normal graph Linux/Windows | [upstream](https://github.com/dtolnay/unicode-ident); `c1ac3afb721f3cea6527bc2255340a04d0de3ca0` |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | inactive lock entry | [upstream](https://github.com/bytecodealliance/wasi); `f136a81add9706ed0b36ac3c4b0da943de8e690d` |
| `wasip2` | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | inactive lock entry | [upstream](https://github.com/bytecodealliance/wasi-rs); `1edbc7add705b075d28436b26057ca9aa5a5a492` |
| `wasm-bindgen` | 0.2.130 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/wasm-bindgen/wasm-bindgen); `c93b8ae848d4d9e6beaeaf9516e18a7cadd818a2` |
| `wasm-bindgen-macro` | 0.2.130 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/macro); `c93b8ae848d4d9e6beaeaf9516e18a7cadd818a2` |
| `wasm-bindgen-macro-support` | 0.2.130 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/wasm-bindgen/wasm-bindgen/tree/main/crates/macro-support); `c93b8ae848d4d9e6beaeaf9516e18a7cadd818a2` |
| `wasm-bindgen-shared` | 0.2.130 | MIT OR Apache-2.0 | normal graph other target | [upstream](https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/shared); `c93b8ae848d4d9e6beaeaf9516e18a7cadd818a2` |
| `windows` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-collections` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-core` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-core` | 0.62.2 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `32c3144490c016fe496a0aed769bce60987a2e9d` |
| `windows-future` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-implement` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-implement` | 0.60.2 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `32c3144490c016fe496a0aed769bce60987a2e9d` |
| `windows-interface` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-interface` | 0.59.3 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `32c3144490c016fe496a0aed769bce60987a2e9d` |
| `windows-link` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `d468916ac27a36fb8a12bafc1bf5c0ec2fe92238` |
| `windows-numerics` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-reference` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-result` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-result` | 0.4.1 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `32c3144490c016fe496a0aed769bce60987a2e9d` |
| `windows-strings` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-strings` | 0.5.1 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `32c3144490c016fe496a0aed769bce60987a2e9d` |
| `windows-threading` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `windows-time` | 0.101.0 | MIT OR Apache-2.0 | normal graph Windows | [upstream](https://github.com/microsoft/windows-rs); `ac9f713f12ba61f08ad93636c7b5d602988b8320` |
| `winnow` | 1.0.5 | MIT | inactive lock entry | [upstream](https://github.com/winnow-rs/winnow); `21b3ab2535a675768a170a851efda83253b9eb21` |
| `wit-bindgen` | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | inactive lock entry | [upstream](https://github.com/bytecodealliance/wit-bindgen); `2e00369a643c0c8048b8636401e36b0cbf2dfb05` |
| `zerocopy` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | inactive lock entry | [upstream](https://github.com/google/zerocopy); `6ad9091bae1e9e2d7007c3c77ee85a3386e688e2` |
| `zerocopy-derive` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | inactive lock entry | [upstream](https://github.com/google/zerocopy); `6ad9091bae1e9e2d7007c3c77ee85a3386e688e2` |
| `zmij` | 1.0.23 | MIT | normal graph Linux/Windows | [upstream](https://github.com/dtolnay/zmij); `7b7cc48b58028e8af7be87e94c0c1c8936f1a57c` |

## Verification and reproduce

```sh
cargo metadata --locked --format-version 1
cargo tree --locked --target all --edges normal,build,dev
cargo tree --locked --all-features --target all --edges normal,build,dev
cargo tree --locked --target x86_64-unknown-linux-gnu --edges normal
cargo tree --locked --target x86_64-pc-windows-msvc --edges normal
```

The exact source revisions above come from each registry package's `.cargo_vcs_info.json`; registry versions and `Cargo.lock` checksums pin the crate contents. No crates are vendored and no binaries are committed. `cargo-deny` and `cargo-audit` were unavailable, so no advisory-scan pass is claimed. License metadata and upstream provenance still require source/security and notice review before any binary release.
