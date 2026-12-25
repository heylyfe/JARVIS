# Third-party notice preservation

These text files were copied verbatim from the exact direct-crate archives identified in [the dependency inventory](../../../docs/JARVIS-VOICE-DEPENDENCIES.md). `SHA256SUMS` covers every copied file; verify from this directory with:

```bash
sha256sum --check SHA256SUMS
```

README copies preserve upstream attribution/license statements; they are not substitute licence texts or independent proof of upstream claims. TinyASR/eSpeak notice texts are preserved here for the separate GPL worker packages; their presence does not make those providers dependencies of the default `lyfe-voice` crate.

## Preserved direct-crate material

| Crate | Preserved files |
|---|---|
| TinyASR 0.1.0 | GPL license and upstream README, including model/YODAS/Silero attribution statements |
| Claxon 0.4.3 | Apache license |
| Ogg 0.9.2 | BSD license |
| CPAL 0.18.2 | Apache license |
| `windows-sys` 0.61.2 | Apache and MIT licenses; Windows Job Object process-tree cleanup |
| `windows-link` 0.2.1 | Apache and MIT licenses; transitive Windows linkage support |
| Hound 3.5.1 | Apache license |
| Serde 1.0.230 | Apache and MIT licenses |
| Serde JSON 1.0.149 | Apache and MIT licenses |
| SHA-2 0.10.9 | Apache and MIT licenses |
| Tempfile 3.27.0 | Apache and MIT licenses; development dependency only |
| eSpeak NG 0.3.0 | Upstream README only; **no standalone license/notice file was present in the inspected archive** |
| Opus Decoder 0.1.1 | Upstream README only, including its libopus BSD statement; **referenced license files were absent** |

## Missing material and distribution gate

- `espeak-ng`, `espeak-ng-data-phonemes`, `espeak-ng-data-dict-en`, and `espeak-ng-data-dict-fr` declare GPL-3.0-or-later but had no standalone licence/notice files in their inspected archives. Obtain exact engine/data/dictionary/voice copyright and licence notices from the pinned upstream revision and original eSpeak NG before distribution.
- `opus-decoder` declares MIT OR Apache-2.0 but omitted its referenced `LICENSE-MIT`/`LICENSE-APACHE`; obtain those and the libopus BSD `COPYING`/copyright notice.
- Silero VAD, TinyASR model datasets, eSpeak data/voices, Rustpotter training material and CC BY speech clips require their own asset-specific notices/attribution. See the dependency inventory and corpus manifest; do not treat crate notices as asset clearance.
- This directory covers available **direct** crate material, not every transitive dependency. A binary-specific distribution requires a complete transitive notice audit and SBOM.

No licence text was invented to fill these gaps. The prototype's GPL and missing-notice issues remain open distribution blockers.
