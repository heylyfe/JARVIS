# Merge runbook for v0.3.13

This file tells Nate how to merge the PR stack by hand.
Use this order. On GitHub, choose **Create a merge commit**. Do not squash or rebase.
Wait for the GitHub checks on `main` to pass after each merge before you merge the next PR.

## 1. Merge order

1. PR #8 - Fix screen task routing and stale Echo tasks for v0.3.13
2. PR #9 - Cut plain-question reply latency and strip Linux release binaries
3. PR #10 - Shrink release zips and cut plain model-turn waste
4. PR #11 - Fix plain-question action routing and JSON-action answers
5. PR #13 - Fix routing after plain turns and strip model tags
6. PR #14 - Stop plain questions from starting Desktop Agent confirmations
7. PR #12 - Audit main: fix running engine state, Echo task growth, and stale control commands
8. PR #15 - Fix four small audit defects: speech cancel, capture errors, Echo timeouts, settings watchdog
9. PR #16 - Drop paraphrased repeated sentences in spoken answers
10. PR #18 - Drop repeats separated by another sentence and keep reasoning out of the spoken answer
11. PR #19 - Bound the reasoning hold by stream silence and plain sentences
12. PR #21 - Catch long-soak repeat and reasoning patterns while streaming

Merge #8, #9, #10, #11 and #13 with no conflicts. PR #14 and PR #15 have conflicts. PR #12 merges cleanly. PR #16 can conflict in docs only. PR #18 is based on PR #16's branch. It merges with no conflict in the twelve-way replay. PR #19 has no conflict. PR #21 merges last and has no conflict in the twelve-way replay.

## 2. The conflicts

Only merges #14, #15 and #16 can conflict. Do not make other source edits. Conflict 4 is here for PR #18, but it did not conflict in the twelve-way replay. PR #19 has no conflict entry; it changes `jarvis/apps/jarvis-host/src/early_speech.rs` and `jarvis/apps/jarvis/src/answer_text.rs`, and Git adds it cleanly on top of PR #18. PR #21 also has no conflict entry; it changes `early_speech.rs` and `answer_text.rs`, and Git adds it cleanly on top of PR #19.

### Conflict 1: `jarvis/apps/jarvis/src/core.rs`

- **File:** `jarvis/apps/jarvis/src/core.rs`
- **PRs that meet here:** PR #9 and PR #14.
- **Lines:** In a clean replay after PR #13, the conflict block is lines 906 to 927. It is inside `fn model_request`, where the `tools` list is built. Look for `let tools =` and the conflict markers.
- **What PR #9 does:** It gives a plain question no tools at all. This saves tool prompt space and stops the model from choosing a tool for a plain question.
- **What PR #14 does:** It removes Echo tools from every model request. For a plain question it also removes tools that always need confirmation and the `screen_task` tool. This stops the model from starting a Desktop Agent confirmation.
- **Resolution:** Keep both ideas. A plain question gets no tools. Every other request gets the normal tools with Echo tools removed. The plain-question branch already has no tools, so PR #14's extra plain-question filter has nothing left to remove.

Replace the conflict markers and everything between them with this exact text:

```rust
        // A plain question needs no tool list. Sending none saves the tool
        // schema tokens and keeps the model from picking a tool for it.
        // Echo tasks must come from an explicit request that the router can
        // read, never from the model. This keeps model prompt text out of
        // Desktop Agent confirmations.
        let tools = if plain_answer_request(&input) {
            Vec::new()
        } else {
            let mut tools = self.tools.definitions();
            tools.retain(|tool| tool.action != ActionClass::Echo);
            tools
        };
```

### Conflict 2: `echo/apps/desktop-agent/src/session.rs`

- **File:** `echo/apps/desktop-agent/src/session.rs`
- **PRs that meet here:** PR #12 and PR #15.
- **Lines:** In a clean replay after PR #12, the conflict block is lines 4200 to 4344. It is in `mod tests` at the end of the file. The shared `#[test]` line above the block is line 4199. Find the block by the test function names.
- **What PR #12 does:** It adds two tests. One checks that the Echo task map keeps only the latest 20 tasks. One checks that a control request that timed out does not run later.
- **What PR #15 does:** It adds three tests. One checks that accepted Echo sockets have 60-second read and write timeouts. One checks that a silent handshake times out with a plain reason. One checks that a silent Echo client is closed with a plain reason.
- **Resolution:** Keep all five tests. Each test needs its own `#[test]` line. The shared `#[test]` above the block belongs to the first test. Add a `#[test]` line before each of the other four tests. Do not change any test body or expected value. Put the PR #12 tests first, then the PR #15 tests.

Replace the shared `#[test]` line, the whole conflict block, and the closing `}` line that follows the block with this exact text:

```rust
    #[test]
    fn the_task_map_keeps_only_recent_tasks() {
        let handle = SessionHandle::new();
        for id in 1..=100 {
            handle.update(json!({"task_id": id, "state": "done"}));
        }
        assert_eq!(handle.tasks().len(), 20);
        assert!(handle.task_status(100).is_some());
        assert!(handle.task_status(1).is_none());
    }

    #[test]
    fn timed_out_control_request_does_not_run_later() {
        let (_client, brain) = mem_pair();
        let handle = SessionHandle::new();
        let mut session = Session::with_handle(
            brain,
            Box::new(crate::LinesPlanner),
            EchoSettings::default(),
            None,
            handle.clone(),
        );
        {
            let control = session.control.as_ref().expect("control channel");
            control.handle.register(control.sender.clone()).unwrap();
        }
        let error = handle.freeze().unwrap_err();
        assert!(error.contains("did not answer in time"), "{error}");
        session.poll_control().unwrap();
        assert!(!session.frozen, "timed-out freeze ran later");
    }

    #[test]
    fn accepted_echo_sockets_have_read_and_write_timeouts() {
        use std::io::{Read, Write};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(
                stream,
                "GET /v1/session HTTP/1.1\r\nHost: {address}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
            )
            .unwrap();
            let mut reply = [0u8; 256];
            let n = stream.read(&mut reply).unwrap();
            assert!(String::from_utf8_lossy(&reply[..n]).starts_with("HTTP/1.1 101"));
            let mut rest = [0u8; 1];
            let _ = stream.read(&mut rest);
        });
        let (stream, _) = listener.accept().unwrap();
        let transport = ServerTransport::accept(stream).unwrap();
        assert_eq!(
            transport.socket.read_timeout().unwrap(),
            Some(Duration::from_secs(60)),
            "the accepted Echo socket has no read timeout"
        );
        assert_eq!(
            transport.socket.write_timeout().unwrap(),
            Some(Duration::from_secs(60)),
            "the accepted Echo socket has no write timeout"
        );
        drop(transport);
        client.join().unwrap();
    }

    #[test]
    fn a_silent_handshake_times_out_with_a_plain_reason() {
        use std::io::Read;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut byte = [0u8; 1];
            let _ = stream.read(&mut byte);
        });
        let (stream, _) = listener.accept().unwrap();
        let error = ServerTransport::accept_with_timeout(stream, Duration::from_millis(100))
            .err()
            .expect("a silent handshake must time out");
        assert!(error.contains("timed out"), "{error}");
        assert!(error.contains("stopped answering"), "{error}");
        client.join().unwrap();
    }

    #[test]
    fn a_silent_echo_client_is_closed_with_a_plain_reason() {
        use std::io::{Read, Write};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(
                stream,
                "GET /v1/session HTTP/1.1\r\nHost: {address}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
            )
            .unwrap();
            let mut reply = [0u8; 256];
            let n = stream.read(&mut reply).unwrap();
            assert!(String::from_utf8_lossy(&reply[..n]).starts_with("HTTP/1.1 101"));
            let mut close = Vec::new();
            let mut chunk = [0u8; 256];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        close.extend_from_slice(&chunk[..n]);
                        if String::from_utf8_lossy(&close).contains("timed out") {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            String::from_utf8_lossy(&close).into_owned()
        });
        let (stream, _) = listener.accept().unwrap();
        let mut transport =
            ServerTransport::accept_with_timeout(stream, Duration::from_millis(100)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let error = loop {
            match transport.recv(Duration::from_millis(20)) {
                Ok(None) => assert!(
                    Instant::now() < deadline,
                    "the silent Echo client did not time out"
                ),
                Ok(Some(_)) => {}
                Err(error) => break error,
            }
        };
        assert!(error.contains("timed out"), "{error}");
        assert!(error.contains("stopped answering"), "{error}");
        let close = client.join().unwrap();
        assert!(
            close.contains("timed out"),
            "the close frame did not give the plain reason: {close:?}"
        );
    }
```

### Conflict 3: `docs/TESTING-WINDOWS.md`

- **File:** `docs/TESTING-WINDOWS.md`
- **PRs that meet here:** PR #8 and PR #16.
- **Lines:** Git may show a conflict block in group 4, where the v0.3.13 speed line and the plain-answer checks meet. Find the block by the conflict markers and the heading `Speed (Linux measured)`.
- **What PR #8 does:** It adds the v0.3.13 checklist text and group 4 items, including the `Speed (Linux measured)` line.
- **What PR #16 does:** It changes the two plain-answer speed lines to measured real-engine numbers and adds the repeat check for "Who wrote Romeo and Juliet?". Commit `d920a31` is based on the nine-way merged doc, so its version also has PR #8's checklist lines.
- **Resolution:** Keep PR #16's version of `docs/TESTING-WINDOWS.md` whole. It has PR #8's lines plus the corrected speed lines and the new repeat check. Do not combine the two versions by hand.

### Conflict 4: `jarvis/apps/jarvis/src/answer_text.rs`

- **File:** `jarvis/apps/jarvis/src/answer_text.rs`
- **PRs that meet here:** PR #16 and PR #18.
- **Lines:** No conflict appears in the eleven-way replay. PR #18 is based on PR #16's branch, so Git adds PR #18's changes on top of PR #16 without conflict markers. In the eleven-way tree, `clean_answer_text` starts at line 61 and `is_repeated_sentence` starts at line 85.
- **What PR #16 does:** It keeps the exact-repeat and short-tail checks in `is_repeated_sentence`, then drops a paraphrased sentence that repeats the previous kept sentence.
- **What PR #18 does:** It drops a repeated sentence even when another sentence sits between them, and in `clean_answer_text` it keeps only the words after the last closing think tag.
- **Resolution:** No hand resolution is needed. Keep the file as Git produces it. If a conflict does appear here, keep both changes: PR #16's paraphrase guard in `is_repeated_sentence` and PR #18's closing-think-tag drop in `clean_answer_text`. PR #19 adds its streaming opening-think-tag change later in the same file, without a conflict. The lines from the eleven-way tree are below (the closing think tag is written with Rust hex escapes):

```rust
/// Removes markup tags from a finished answer and keeps its words. When the
/// model leaves hidden reasoning in front of a closing think tag, only the
/// words after the last tag are spoken.
pub fn clean_answer_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = match text.rfind("\x3c/think\x3e") {
        Some(at) => &text[at + "\x3c/think\x3e".len()..],
        None => text,
    };
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(len) = tag_len(rest) {
            rest = &rest[len..];
        } else {
            let ch = rest.chars().next().expect("starts with <");
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out.push_str(rest);
    let cleaned = collapse_spaces(&out).trim().to_string();
    drop_repeated_sentences(&cleaned)
}

/// True when `next` repeats the previous sentence or its short ending, with
/// no new information. Small models often say the answer, then say it again.
fn is_repeated_sentence(previous: &str, next: &str) -> bool {
    if same_sentence(previous, next) {
        return true;
    }
    let prev: Vec<String> = words(previous).iter().map(|word| canonical_word(word)).collect();
    let tail: Vec<String> = words(next).iter().map(|word| canonical_word(word)).collect();
    if !tail.is_empty()
        && tail.len() <= 3
        && tail.iter().all(|word| prev.iter().any(|earlier| earlier == word))
    {
        return true;
    }
    is_paraphrased_sentence(previous, next)
}
```

## 3. No test file edits during the merge

No PR may change a test file during the merge. Do not edit any test by hand.

- PR #8 already has its test fix in its own branch, commit `e52abde`. `clear_screen_requests_go_to_core_instead_of_name_hint` accepts the stripped task text `open notepad` after PR #13. Do not edit this test again.
- PR #11 already has its `plain_history` test fix in its own branch, commit `986ba95`. Do not edit this test again.
- PR #9, #10, #13, #14, #12, #15, #16, #18, #19 and #21 need no test file change.
- The only test file in a conflict is `echo/apps/desktop-agent/src/session.rs` at PR #15. Resolve it by keeping the two tests from PR #12 and the three tests from PR #15, exactly as shown in Section 2. Do not change any test body or expected value.

Nothing needs a hand edit because the twelve-way merged tree was checked as one tree: 1,740 tests passed, 0 failed, 10 ignored, and all 30 Windows cross-checks passed. The test changes needed for the combined behavior are already in the PR branches.

## 4. Order of work and checks

1. Merge PR #8, #9, #10, #11 and #13 in that order. They have no conflicts. Wait for the GitHub Linux and Windows checks on `main` after each merge.
2. Merge PR #14. Resolve Conflict 1 in `jarvis/apps/jarvis/src/core.rs`. Complete the merge commit. Wait for the GitHub checks.
3. Merge PR #12. It has no conflict. Wait for the GitHub checks.
4. Merge PR #15. Resolve Conflict 2 in `echo/apps/desktop-agent/src/session.rs`. Complete the merge commit. Wait for the GitHub checks.
5. Merge PR #16. A docs conflict can appear in `docs/TESTING-WINDOWS.md`. If it does, resolve Conflict 3 by keeping PR #16's version of the file whole. Complete the merge commit. Wait for the GitHub checks.
6. Merge PR #18. It is based on PR #16's branch. In the twelve-way replay it has no conflict in `jarvis/apps/jarvis/src/answer_text.rs`. If a conflict does appear there, resolve Conflict 4 with the exact text in Section 2. Complete the merge commit. Wait for the GitHub checks.
7. Merge PR #19. In the twelve-way replay it has no conflict. Complete the merge commit. Wait for the GitHub checks.
8. Merge PR #21. In the twelve-way replay it has no conflict. Complete the merge commit. Wait for the GitHub checks.
9. Pull `main` at the commit from step 8. This is the final twelve-way tree. Run the checks below after step 8, not before, because PR #16, PR #18, PR #19 and PR #21 change speech code.
10. Only after all checks below and GitHub CI on final `main` pass, create the tag `v0.3.13` on that final `main` commit and push the tag. Do not push to `main` directly.

### Full workspace tests (after step 8)

There is no root `Cargo.toml` workspace. The full workspace test set is the 30 crates in the Linux job of `.github/workflows/ci.yml`. From the repo root, run this loop:

```bash
crates=(
  jarvis/apps/jarvis-settings
  jarvis/apps/jarvis-window
  jarvis/apps/jarvis-host
  jarvis/apps/jarvis-pill
  jarvis/apps/jarvis
  jarvis/services/voice
  echo/apps/desktop-agent
  echo/third_party/echo-gate
  shared/apps/audio
  shared/apps/automation/macros
  shared/apps/backgrounds
  shared/apps/daily-core
  shared/apps/network
  shared/apps/notepad
  shared/apps/notifications
  shared/apps/resource-engine
  shared/apps/resource-engine-bench
  shared/apps/session
  shared/apps/settings
  shared/apps/settings/app
  shared/apps/setup/launcher
  shared/apps/weather
  shared/apps/workspaces
  shared/apps/workspaces/app
  shared/crates/ai-cli
  shared/crates/clipboard-config
  shared/crates/design-tokens
  shared/crates/hotkeys
  shared/crates/screenshot-config
  shared/crates/syntax-highlight
)
for crate in "${crates[@]}"; do
  cargo check --locked --manifest-path "$crate/Cargo.toml" || exit 1
  cargo test --locked --manifest-path "$crate/Cargo.toml" || exit 1
done
for crate in jarvis/services/voice jarvis/apps/jarvis-host; do
  cargo check --locked --manifest-path "$crate/Cargo.toml" --features native-audio || exit 1
done
echo "ALL LINUX CHECKS PASSED"
```

Expected result on this tree: 30 of 30 crates pass check and test; 1,740 passed, 0 failed, 10 ignored; both `native-audio` checks pass.

### Windows cross-checks (after step 8)

Use the same 30 crates. Run this on Linux or WSL with the `x86_64-pc-windows-gnu` Rust target and a MinGW linker installed:

```bash
for crate in "${crates[@]}"; do
  cargo check --locked --target x86_64-pc-windows-gnu --manifest-path "$crate/Cargo.toml" || exit 1
done
echo "ALL 30 WINDOWS CHECKS PASSED"
```

Expected result: 30 of 30 crates pass. This covers the Windows-only code in `jarvis-window`, `jarvis-pill`, and the Windows code paths in the other crates.

### Where the Linux zip comes from

The release zip for users comes from the Linux job in `.github/workflows/release.yml`. Pushing the tag `v0.3.13` starts that workflow. It builds the release programs, strips them, fetches the verified voice models, makes `dist/Jarvis-v0.3.13-linux-x64.zip`, recompresses the voice model inside it, and attaches it to the GitHub release as the `jarvis-linux-x64` artifact. Use that zip as the release zip.

A local copy already exists at `dist/Jarvis-v0.3.13-linux-x64.zip`. If you want a fresh local Linux zip, run the same steps as the Linux job in `.github/workflows/release.yml` from the final `main` commit:

1. Build the seven release programs. Build `jarvis/apps/jarvis-host` with `--features native-audio`.
2. Strip the seven release programs.
3. Run `pwsh -NoProfile -ExecutionPolicy Bypass -File packaging/fetch-voice-models.ps1 -OutDir dist/voice-models`.
4. Stage the files in `dist/linux` as the workflow shows, then make the zip.
5. Run `python3 packaging/recompress-zip.py dist/Jarvis-v0.3.13-linux-x64.zip`.

Do not ship a local zip unless it was built from the final `main` commit and contains no `fr-de.tzf`.

## 5. Do not touch

- **No `fr-de.tzf` anywhere.** Do not put `fr-de.tzf` in a commit, a stage folder, a zip, an upload, or a release. The voice files in the release are `voice/en-ru-uk.tzf`, `voice/silero_vad.onnx`, `voice/silero-vad-v6.2-F32.gguf` and the three voice workers (`tinyasr-worker`, `espeak-ng-worker`, `transcribe-worker`). The release workflow rejects `voice/fr-de.tzf`. On Windows after install, `Test-Path "$J\voice\fr-de.tzf"` must be `False`.
- **No version change before the tag.** PR #8 already sets the version to v0.3.13 and updates the README and packaging text. Do not edit version numbers in Cargo files, README files, or packaging files before tagging. The tag must be `v0.3.13` and must match the manifests and the first line of both README files. The release workflow checks this.
- **No push to `main`.** Do not push directly to `main`. Merge each PR through GitHub in the order above. Do not merge anything else into `main` while this stack is being merged.

## 6. Checks only Nate can do on the real Windows PC

Use the Windows zip built by the release workflow for tag `v0.3.13`, not a local build. Follow `docs/TESTING-WINDOWS.md`, especially group 4.

- Install from the release zip in a folder with a space in its path. Check that the five programs, two voice workers, `en-ru-uk.tzf`, and `silero_vad.onnx` are installed. Check that there is no `fr-de.tzf`. Run the installer again and check that it repairs a damaged voice file.
- Check the global window hotkey and the pill overlay. The pill must show at the top of the screen, change state with wake and listening, and stay usable with the tray menu.
- Check real sound: microphone listening, wake word, push-to-talk, and spoken answers from the speakers. Check that a sound device error gives a plain message and does not leave speech stuck.
- Check Echo with the real Echo Windows client, UIA, and a visible desktop: a screen task asks for confirmation and runs, a clear screen request reaches Echo, a task lost after an Echo restart or stop does not block later requests, stray yes/no/confirm says there is nothing waiting, and cancel, deny, and panic stop work. Check that a timed-out control request does not act later.
- Check plain answers and the repeat fix by voice and typed input: answers are one or two short sentences, no JSON or angle-bracket tags are spoken, and asking “Who wrote Romeo and Juliet?” several times gives one sentence each time.
- Download both zips from the GitHub release page and check that the Windows zip from the release workflow is the one that installs and runs on the real PC.
