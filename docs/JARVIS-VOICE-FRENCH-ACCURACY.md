# TinyASR French accuracy investigation

Date: 2026-12-20. Scope: the same eight pinned CC BY 4.0 clips used by `real-speech.corpus.json`, including the same four French clips from two speakers. All runs use the existing GPL-pinned `fr-de.tzf` (`18d414e8063fc51930fde88790432d1072043f8a23962c494371471d3cdbb4dc`) and Silero VAD (`f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31`). No unlicensed or unpinned asset was introduced.

## Decision

**Keep the existing default: finished-recording decoding, beam 4, two threads.** No tested setting meaningfully fixes the French proper-name errors. Streaming beam 1 produces a small WER reduction but no additional exact match, leaves the principal names wrong, and substantially increases latency and CPU. The new streaming options are exposed for evaluation, but their defaults remain `low_cpu=true` and `decode_rtf=0.1`; the production benchmark configuration is unchanged.

No alternate French model was validated. The pinned upstream model-inventory request failed with GitHub API rate limiting after one retry, so this investigation does not claim that other model files were compared.

## What was tried

One measured trial per clip was used for screening, followed by five measured repetitions plus one excluded warmup for the baseline and strongest challenger. Every provider used the identical corpus, model files, audio decode path, worker executable path, and two-thread setting.

| Settings | French mean WER | Exact match | Observation |
|---|---:|---:|---|
| Finished, beam 1 | 0.195238 | 0/4 | Worse than beam 4 |
| Finished, beam 4 / 8 / 16 | 0.179960 | 0/4 | Identical transcripts; larger beams only cost more |
| Streaming, `low_cpu=true`, beam 1 | 0.167460 | 0/4 | Best screening WER; one clip improves from 0.25 to 0.20 |
| Streaming, `low_cpu=true`, beam 4 / 8 / 16 | 0.179960 | 0/4 | No proper-name fix |
| Streaming, `low_cpu=false`, beam 1, `decode_rtf=0.05` or `0.1` | 0.167460 | 0/4 | Same WER as low-CPU beam 1; higher resource cost |
| Streaming, `low_cpu=false`, beam 4, `decode_rtf=0.05`, `0.1`, or `0.2` | 0.179960 | 0/4 | No improvement |
| Streaming, `low_cpu=false`, beam 8, `decode_rtf=0.05` | 0.179960 | 0/4 | No improvement and highest screening latency |

Full screening evidence:

- [french-settings.config.json](../benchmarks/voice/french-settings.config.json) and [french-settings-screening.json](../benchmarks/voice/results/french-settings-screening.json)
- [french-streaming-options.config.json](../benchmarks/voice/french-streaming-options.config.json) and [french-streaming-options.json](../benchmarks/voice/results/french-streaming-options.json)

The worker now accepts `--low-cpu true|false` and `--decode-rtf <positive-finite>` for reproducible follow-up tests. Invalid RTF values are rejected. Finished-recording mode does not use these streaming controls.

## Repeated before/after

Full evidence: [french-before-after.config.json](../benchmarks/voice/french-before-after.config.json) and [french-before-after.json](../benchmarks/voice/results/french-before-after.json). Each provider has 40 measured trials across all eight clips and zero errors.

| Metric | Before: finished beam 4 | Challenger: streaming beam 1, low CPU | Decision impact |
|---|---:|---:|---|
| Overall mean WER | 0.117758 | 0.111508 | Small absolute improvement |
| French mean WER | 0.179960 | 0.167460 | One clip changes from 0.25 to 0.20 |
| French exact-match rate | 0 | 0 | No exact-match improvement |
| English mean WER / exact | 0.055556 / 0.75 | 0.055556 / 0.75 | Unchanged |
| French wall p50 | 614.777 ms | 1,664.638 ms | About 2.7× higher |
| French wall p95 | 849.076 ms | 2,717.066 ms | About 3.2× higher |
| Overall wall p50 / p95 | 478.913 / 762.967 ms | 662.280 / 2,658.516 ms | Material latency regression |
| Sampled CPU total, all 40 trials | 26,260 ms | 71,140 ms | About 2.7× higher |
| Max sampled RSS | 152,702,976 bytes | 142,856,192 bytes | Sampled RSS only, not private commit |

Per-clip French WER before → challenger:

| Clip | Before | Challenger | Result |
|---|---:|---:|---|
| `1406_1028_000000` | 0.022222 | 0.022222 | Unchanged; `fus` → `suis` remains |
| `1406_1028_000019` | 0.400000 | 0.400000 | Unchanged WER; `schahriar` and `scheherazade` remain wrong |
| `296_1028_000005` | 0.047619 | 0.047619 | Unchanged; `sultan` → `suton` remains |
| `296_1028_000028` | 0.250000 | 0.200000 | Small improvement, but `Dinarzade`, `ne fout pas paraiseuse`, and other errors remain |

## Interpretation and limits

- Beam widths 4, 8, and 16 produce identical finished transcripts, and most streaming variants retain the same substitutions. This is evidence against beam width as the primary cause.
- Errors persist across finished and streaming decode paths. Audio durations agree with the pinned dataset metadata within 13 ms, so simple whole-clip truncation does not explain the results. A codec/model comparison was not performed.
- The references contain literary and proper names including `schahriar`, `scheherazade`, and `Dinarzade`. The available evidence is consistent with acoustic/model vocabulary or training limitations, but it cannot prove which factor dominates.
- WER normalization preserves accents and apostrophes and ignores case/punctuation; the reported substitutions are not merely capitalization or punctuation differences. Compound-word and semantic normalization limitations still apply.
- Four French clips from two speakers are too few for a general French accuracy estimate. No noise, accent, technical-command, alternate-codec, or alternate-model conclusion is made.

The next useful accuracy step is a licensed, pinned alternate-model/codec comparison and a larger French corpus, not further beam tuning on these four clips.
