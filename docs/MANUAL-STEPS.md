# Manual steps for Nate (v0.3.13 stack)

These steps need a machine with git access. The plain-answer rule and the two commits touch source files over about 40 KB, so they could not be sent over the push route from the build sandbox. Apply them on the final merged tree before building the release zips.

## 1. Plain-answer rule against role-play and fictional identity

- File: `jarvis/apps/jarvis/src/llama_server.rs`
- Line: 1179 in the eleven-way tree. That is the prompt string in `plain_text_system()`. `completion_request()` calls `plain_text_system(request)` at line 1208. The two lines are unchanged in the twelve-way tree.
- Append this exact text to the prompt string on line 1179, before the closing quote and semicolon:

  `Do not role-play or take on a fictional identity; "Jarvis" is only the user's address to you, not the Star Trek character.`

- Why: the prompt starts `You are JARVIS.` When the user says `Jarvis, what is the capital of France?`, the model treats the vocative "Jarvis" as a cue to answer as the Star Trek character instead of just answering the question. The new sentence says not to role-play or take a fictional identity, and that "Jarvis" is only how the user addresses it, not the Star Trek character.

## 2. Two local commits for plain-answer thinking and token budget

Apply both commits in this order on top of the final merged tree:

```bash
git cherry-pick 3955c8a e9fa970
```

They are on the local branch `fix/drop-separated-repeats`. If that branch is not available, make the same changes by hand.

- `3955c8a` — message: `Keep plain-answer reasoning out of spoken content`
  - Changes `completion_request()` in `jarvis/apps/jarvis/src/llama_server.rs`: the request body's `chat_template_kwargs` goes from `{"enable_thinking": false}` to `{"enable_thinking": plain_text}`.
  - What it does: turns thinking on for plain answers only. LFM3's reasoning then goes to `reasoning_content`, which Jarvis does not speak, instead of a reasoning preamble in `content`. Adds regression tests in `jarvis/apps/jarvis/src/llama_server/tests.rs`.
- `e9fa970` — message: `Leave room for hidden reasoning in plain-answer token budget`
  - Full message body: `With thinking enabled, a long hidden reasoning pass can use all 256 output tokens and leave an empty answer. Give plain answers twice the configured token budget, capped at 1024, so reasoning and the spoken answer both fit. Assert the plain request uses 512 tokens.`
  - Changes `completion_request()` in `jarvis/apps/jarvis/src/llama_server.rs`: adds `let output_tokens = if plain_text { config.max_output_tokens.saturating_mul(2).min(1024) } else { config.max_output_tokens };` and uses `output_tokens` in the request's `n_predict`. Adds one assertion in `jarvis/apps/jarvis/src/llama_server/tests.rs` that the plain request uses 512 tokens.

## 3. Engine stall after the length error

- What is known: on later turns the first chunk sometimes takes 20 to 27 seconds. It follows `Model generation did not finish normally: Some(String("length"))`, logged at `jarvis/apps/jarvis/src/llama_server.rs:855`. In the eleven-way 69-turn soak, the llama-server pid changed twice (new engine pid at turns 14 and 68) and the host stayed up. The old log showed `Model generation did not finish normally: Some(String("length"))` at about 265 s and a `llama-server request exceeded 120000 ms` timeout near the end. With thinking on, hidden reasoning shares the output token budget; `e9fa970` gives plain answers twice the budget (capped at 1024), but stalls still happen. The extra hold in `early_speech.rs` is gone; the delay is now in the engine. In the twelve-way 81-turn soak, the llama-server pid changed twice (new engine pid at turns 14 and 75, at 202.6 s and 2526.5 s), both after `Model generation did not finish normally: Some(String("length"))`; the host stayed up. First-word latency was 28.655 s median and 49.163 s slowest (turn 38).
- What to look at: the llama-server stderr and engine log around `Model generation did not finish normally`; whether the engine exits and restarts or only stalls, and the time from request to first chunk. Check the request's `n_predict` at `llama_server.rs:1297` against `config.max_output_tokens` (`llama_server.rs:104`, default 256; check the host setting at line 164) and whether hidden reasoning uses the budget before any answer. Check how `finish_reason == "length"` and `reasoning_content` are handled in `llama_server.rs` around the response read and at line 855. Check the prompt/context size, model reload, and system load at the slow turns; compare turn numbers and engine pid changes in the host log.

## 4. Windows checks only Nate can do

Follow `docs/TESTING-WINDOWS.md` on a real Windows 10/11 x64 PC and tick the boxes yourself. Use the Windows zip built from the final merged tree.

- Start with group 4, `New in v0.3.13: retest with the new zips` (`docs/TESTING-WINDOWS.md:75`). Tick the plain-answer checks at line 91: answers start faster, no JSON or tags are spoken, and "Who wrote Romeo and Juliet?" repeated gives one answer, not a repeat. Also tick the clear-screen request, Echo restart/stop, stray yes/no/confirm, speed, and soak/fault checks in group 4.
- Tick group 1 (`docs/TESTING-WINDOWS.md:27`): install from the zip in a folder with spaces, repeat install repairs a damaged voice file, no `fr-de.tzf` in the zip or install, settings/About version `0.3.13`, and uninstall.
- Tick group 2 (`docs/TESTING-WINDOWS.md:56`): Monitor numbers and "What's eating my GPU?" with a real GPU.
- Tick group 3 (`docs/TESTING-WINDOWS.md:61`): push-to-talk, timer survives host restart, quiet hours, French speech, game mode, Echo drive mode/long job card/undo, panic key twice, pill click-through, tray, wake pill/pet, multi-monitor/DPI, and real microphone/wake-word checks. These need the real mic, speakers, Echo Windows client, and a visible desktop.
