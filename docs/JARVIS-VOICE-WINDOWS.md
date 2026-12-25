# Windows and Linux verification assessment

Assessment date: 2026-12-20. Target: Windows 11 x64 on Ryzen 5 9600X, Radeon RX 9060 XT 16 GB, 16 GB RAM. Development container: x86_64 Linux, rustc/cargo 1.100.1, with `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc` Rust targets installed.

**Windows MSVC compile checking passes for the default crate, its permissive native/codec/wake features, and both separate GPL workers. No Windows application was linked or run, no Windows test was executed, and no physical microphone, speaker, WASAPI, AMD GPU, or owner-hardware test was performed.** The owner is away from her Windows PC; the checklist below is deliberately marked **UNRUN**. Linux real-provider inference is not Windows verification.

## Exact compile evidence

From `services/voice`, these commands completed successfully:

```bash
cargo check --locked --target x86_64-pc-windows-msvc --all-targets
cargo check --locked --target x86_64-pc-windows-msvc --all-targets \
  --features native-audio,corpus-codecs
```

From each of `services/voice-tinyasr` and `services/voice-espeak`:

```bash
cargo check --locked --target x86_64-pc-windows-msvc --all-targets
```

Classification: **cross-compile-type checking only** (`cargo check`), not a linked Windows binary and not a runtime test. The default crate's normal/build dependency tree contains no TinyASR/eSpeak packages. CI must not enable optional audio/ASR/TTS features or download models.

The 11 process integration tests, including worker → child → grandchild cleanup cases, also compile for MSVC. They passed on Linux using dedicated process groups. Windows uses kill-on-close Job Objects, but no Windows test was executed and nested-job/runtime behavior remains unverified.

Earlier CPAL 0.18.2 checking exposed API errors in voice code. Fixes included stable `DeviceId`/`DeviceDescription` names, plain `u32` sample rates, `StreamConfig` by value, Linux-only resource import gates, and removal of an unused playback field. Device enumeration reports a backend-qualified stable ID and display name. Selection accepts the ID first, then display name; duplicate-name fallback remains ambiguous. CPAL describes IDs as stable across restarts/disconnections/reboots only where the backend supports it.

The equivalent native Linux command remains blocked before voice/CPAL code compilation:

```bash
cargo check --locked --all-targets --features native-audio
```

Result: `alsa-sys 0.4.0` build script failed because `pkg-config`/ALSA metadata was unavailable. No ALSA/pkg-config system package was installed. Classification for Linux CPAL: **build blocked; not compiled or device-tested in this container**.

## Component status

| Component | Linux evidence | Windows evidence | Classification / limitation |
|---|---|---|---|
| WAV, FLAC/Opus decode, resampling, bounded buffer | Automated tests and eight real clips passed | All-target compile-check passed | Windows runtime not verified |
| Energy VAD and segmentation | Automated tests and real file demos passed | Compile-check only | Energy VAD, not a standalone neural VAD; no device test |
| Canonical contract and JSONL process transport | 54 default library tests + 11 process integration tests passed | Compile-check only | No direct build against Core on either OS |
| Error/cancellation/incremental TTS | Cross-process `busy`, `timeout`, active/external `cancelled`, early-chunk, and descendant-tree regressions passed | Compile-check only | Linux process groups passed; Windows Job Objects and physical playback cancellation are unverified |
| Push-to-talk and barge-in | Scripted press/release and active-playback interruption passed; 250 ms test bound, timeout branch, and stop metrics checked | Compile-check only | Console toggle, 100 ms demo bound, WASAPI acknowledgement, and audible stop are UNRUN on Windows |
| TinyASR worker | Real English/French inference; 40 measured trials over four clips per language, zero errors | MSVC compile-check only | No Windows inference, SIMD validation, or owner-CPU measurement |
| eSpeak NG worker | Real non-silent English/French synthesis; 40 measured trials and canonical streaming test passed | MSVC compile-check only | Robotic voice; no Windows synthesis/playback/listening test |
| Template wake word | Synthetic-audio unit tests on Linux | MSVC compile-check only | No wake accuracy or idle-CPU measurement |
| CPAL input/output | Build blocked by missing `pkg-config`/ALSA metadata | MSVC all-target compile-check passed | **No physical capture/playback evidence on either OS** |
| Real end-to-end file demo | Separate real TinyASR/eSpeak workers with mock Core/output passed | Not run | Not physical audio or real Core integration |
| AMD Radeon acceleration | Not measured | Not measured | No GPU collector or compatible runtime test |

## Windows-specific risks still to test

- Actual MSVC linking and the complete dependency graph; `cargo check` does not prove linker success.
- WASAPI default-format negotiation, raw stream callbacks, sample-format conversion, channel conversion, buffer latency, hotplug/disconnect, and device selection.
- Microphone permission, default non-admin operation, visible activity indication, physical stop, and output device selection by stable ID.
- TinyASR SIMD dispatch on Ryzen 5 9600X, English/French inference, cold/warm latency, and resident memory under MSVC.
- eSpeak NG data extraction paths, non-ASCII Windows profile paths, temporary-file ACLs, voice loading, incremental synthesis, and playback.
- Template wake word with real recorded reference clips (`voice-demo --microphone --wake-ref a.wav --wake-ref b.wav`); real wake behavior remains untested.
- FLAC/Ogg Opus decoding and path handling on Windows; pure-Rust compilation is not codec conformance evidence.
- Native `.exe` resolution, output ACLs, and temporary cleanup. Unix mode `0700` is not a Windows ACL test. Job Object assignment, nested-job restrictions, kill-on-close behavior, linking, and descendant termination require native Windows runtime tests.
- CPU-first behavior on AMD. No NVIDIA CUDA assumption is made. Vulkan/DirectML/ROCm support is provider/build-specific and unverified.
- Process-tree private commit, working set, shared GPU memory, dedicated VRAM, idle CPU, and gaming impact. Linux RSS values do not satisfy these Windows measurements.
- GPL worker/model packaging and missing upstream notices, libopus notices, model/voice redistribution rights, and binary-specific SBOMs.

## Owner's native Windows checklist — UNRUN

Run later on the owner's Windows 11 machine after reviewing/approving dependencies, model storage, microphone consent, and licences. Use PowerShell with the stable MSVC Rust toolchain, a physical input/output device, and the repository root as the current directory. These commands build and test locally; they do not merge or push anything.

### 1. Native default build and test suite (no hardware or model downloads)

```powershell
$Repo = (Get-Location).Path
$Assets = "C:\lyfeos-assets"
New-Item -ItemType Directory -Force "$Repo\target\voice-windows" | Out-Null

Set-Location "$Repo\services\voice"
cargo build --locked --all-targets
cargo test --locked
cargo build --locked --release --features native-audio --bin voice-demo

Set-Location "$Repo\services\voice-tinyasr"
cargo build --locked --release
cargo test --locked

Set-Location "$Repo\services\voice-espeak"
cargo build --locked --release
cargo test --locked
```

Expected: each Cargo command exits with code 0; every default voice test suite reports `test result: ok`, including all 11 process integration tests and their six descendant-tree cases; the TinyASR real-asset integration test remains `ignored` unless explicit test assets are supplied; the eSpeak worker's bundled-data test may run without a model download. No audio device is opened by the default voice tests. Any failure must be recorded rather than relabelled as a pass.

### 2. Verify the explicitly installed models

Place the already approved files `en-ru-uk.tzf`, `fr-de.tzf`, and `silero_vad.onnx` in `C:\lyfeos-assets`. This checklist does not download them.

```powershell
Get-FileHash "$Assets\en-ru-uk.tzf" -Algorithm SHA256
Get-FileHash "$Assets\fr-de.tzf" -Algorithm SHA256
Get-FileHash "$Assets\silero_vad.onnx" -Algorithm SHA256
```

Expected hashes, respectively:

```text
78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69
18d414e8063fc51930fde88790432d1072043f8a23962c494371471d3cdbb4dc
f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31
```

Stop if a file is missing or a hash differs. Do not substitute an unverified model.

### 3. Enumerate the physical WASAPI devices

```powershell
$Demo = "$Repo\services\voice\target\release\voice-demo.exe"
$TinyAsr = "$Repo\services\voice-tinyasr\target\release\tinyasr-worker.exe"
$ESpeak = "$Repo\services\voice-espeak\target\release\espeak-ng-worker.exe"

& $Demo --list-devices
```

Expected: `Inputs: [...]` and `Outputs: [...]` JSON arrays containing the physical microphone and speaker, with `id`, `name`, and backend descriptions; exit code 0. Record the exact IDs. The current demo uses default devices; this enumeration does not prove end-to-end custom-ID selection.

### 4. Physical push-to-talk microphone check with real ASR and TTS

Create an ignored output directory, then run English push-to-talk capture. This step writes the real eSpeak response to a WAV through `MockAudioOutput`; it deliberately does not use the physical speaker, which is tested separately next.

```powershell
New-Item -ItemType Directory -Force "$Repo\target\voice-windows" | Out-Null
& $Demo --microphone --language en `
  --tinyasr-worker $TinyAsr `
  --tinyasr-model "$Assets\en-ru-uk.tzf" `
  --tinyasr-fr-model "$Assets\fr-de.tzf" `
  --tinyasr-vad "$Assets\silero_vad.onnx" `
  --tinyasr-finished --espeak-worker $ESpeak `
  --output "$Repo\target\voice-windows\ptt-en-response.wav" `
  --events "$Repo\target\voice-windows\ptt-en-events.jsonl" `
  --threads 2 --beam 4
```

Expected initial output:

```text
Push-to-talk active; press Enter to start, Enter again to end, or type q then Enter to quit.
```

Perform these actions slowly, leaving the process running between them:

1. Press Enter once. Expected: `Push-to-talk ON; speak now`.
2. Say **“Show memory use.”** Wait one second, then press Enter again. Expected: `Push-to-talk OFF; utterance ended`.
3. Wait three seconds for ASR/TTS, then type `q` and press Enter.

Expected after quit: exit code 0; a `listening_started` event whose `mode` is `push_to_talk`; at least one `segment_started` and one final `transcription` event containing the spoken words; a real eSpeak `synthesis_started` event; final metrics with at least one started/completed segment, `"errors":0`, and `"dropped_segments":0`; and a non-empty `ptt-en-response.wav`. `cancelled` may increment when `q` intentionally stops capture. The initial press must not increment `barge_in_stops`, because no speech is active.

Repeat with `--language fr`, say **« Affiche la mémoire. »**, and use `ptt-fr-response.wav` / `ptt-fr-events.jsonl`. Record the actual transcript; do not assume recognition accuracy. If no segment completes, record whether ON/OFF appeared, the physical input ID and permission state, and the complete event/metrics output. This remains a mock-Core test, not action execution.

### 5. Physical speaker check with real eSpeak NG synthesis

```powershell
& $Demo --text "This is a LyfeOS voice test." --language en `
  --espeak-worker $ESpeak --playback `
  --events "$Repo\target\voice-windows\speaker-events.jsonl"
```

Expected: the default physical speaker audibly plays a robotic English voice saying the test sentence; structured synthesis/playback events are printed; the final metrics JSON reports `"errors":0`; exit code 0. No microphone or ASR model is used in this step. If no audio is heard, record the selected output ID, Windows permission/state, and error output; do not mark playback as passing.

### 6. Physical barge-in check

Use a short first utterance so the mock-Core echo is still playing when the second press occurs.

```powershell
& $Demo --microphone --playback --language en `
  --tinyasr-worker $TinyAsr `
  --tinyasr-model "$Assets\en-ru-uk.tzf" `
  --tinyasr-fr-model "$Assets\fr-de.tzf" `
  --tinyasr-vad "$Assets\silero_vad.onnx" `
  --tinyasr-finished --espeak-worker $ESpeak `
  --events "$Repo\target\voice-windows\barge-in-events.jsonl" `
  --threads 2 --beam 4
```

1. Press Enter once (`ON`), say **“Show memory use.”**, then press Enter again (`OFF`).
2. As soon as the audible answer starts, press Enter once more (`ON`) to begin a new utterance. Expected: playback stops promptly and `Push-to-talk ON; speak now` appears. The demo allows 100 ms for active synthesis/playback to acknowledge cancellation; this is not a hard real-time or measured WASAPI buffer-drain guarantee.
3. Say **“Cancel.”**, press Enter (`OFF`), wait three seconds, then type `q` and press Enter.

Expected after quit: exit code 0; the interrupted request has `playback_started` followed by output `cancelled`, not `playback_finished`; final metrics have `"barge_in_stops":1` or greater, `"barge_in_timeouts":0`, `"errors":0`, and `"barge_in_stop_max_us"` at or below `100000`. Record the actual maximum and whether sound stopped when ON appeared. A metric below 100000 µs measures cancellation acknowledgement in the demo, not physical acoustic latency. If playback continues, a timeout/error appears, or the count is zero, mark barge-in as failed and paste the complete output.

The Enter key controls only this demo process; it is not a global hotkey. A successful run still does not verify wake-word accuracy, hard process-tree cancellation on Windows, or production device selection.

### 7. Record the result

Start a transcript before step 1 with `Start-Transcript -Path "$Repo\target\voice-windows\windows-transcript.txt"` and stop it after the checks with `Stop-Transcript`. Paste back the complete transcript plus `ptt-en-events.jsonl`, `ptt-fr-events.jsonl`, `speaker-events.jsonl`, and `barge-in-events.jsonl`; also paste the final metrics line from each run, the generated WAV sizes from `Get-Item "$Repo\target\voice-windows\*.wav" | Select-Object Name,Length`, Windows/build versions, device IDs, model hashes, physical permissions, cold/warm latency, process-tree private bytes/working set, dedicated/shared GPU memory, offline network-blocked behavior, and gaming frame-time comparison. Redact usernames/profile paths if desired, but do not omit errors or event sequences. Do not mark microphone, playback, barge-in, or the subsystem Windows-ready until these checks pass. Do not relabel the recorded Linux JSON as Windows evidence.
