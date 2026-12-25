# JARVIS vault memory and morning-brief owner test

**Status: UNRUN on the owner PC. Nothing ran on Windows.** Automated evidence is from the Linux container only. No Windows executable, MSVC check, Notepad UI, Calendar/Clock UI, audio or owner-hardware test was run.

Use a disposable vault and disposable settings/log files. These steps are for the owner to run later; they are not results.

## Owner-PC steps

1. In PowerShell, select `vibe/main` in the LyfeOS checkout. Create the smoke files outside any private vault:

   ```powershell
   $root = "$env:USERPROFILE\Documents\JARVIS Memory Smoke"
   $vault = "$root\vault"
   $settings = "$root\settings.json"
   $fullAccess = "$root\full-access.json"
   $log = "$root\actions.jsonl"
   New-Item -ItemType Directory -Force $vault, "$vault\Private", "$vault\Excluded" | Out-Null
   @"
   # Visible Smoke
   ownershared visible topic marker
   "@ | Set-Content -Encoding utf8 "$vault\visible.md"
   @"
   # Private Smoke
   ownershared must never appear
   "@ | Set-Content -Encoding utf8 "$vault\Private\private.md"
   @"
   # Excluded Smoke
   ownershared must never appear
   "@ | Set-Content -Encoding utf8 "$vault\Excluded\excluded.md"
   @"
   ---
   ai: false
   ---
   # Opted Out
   ownershared must never appear
   "@ | Set-Content -Encoding utf8 "$vault\opted-out.md"
   @"
   ---
   tags: [today]
   ---
   # Today Smoke
   owner brief marker #today
   "@ | Set-Content -Encoding utf8 "$vault\today.md"
   @"
   {
     "version": 2,
     "values": {
       "vault_mcp.exclude": {
         "type": "string_list",
         "value": ["Excluded/"]
       }
     }
   }
   "@ | Set-Content -Encoding utf8 $settings
   ```

2. Start Core with the explicit vault, read-only owner-settings input, and disposable Full Access files:

   ```powershell
   cd apps\jarvis
   cargo run --locked --bin jarvis -- `
     --vault-root $vault `
     --vault-settings $settings `
     --full-access-settings $fullAccess `
     --action-log $log
   ```

3. Enter `what do you know about ownershared`. Expected: an immediate read-only answer with bounded extracts and `Visible Smoke (visible.md)` as a source. `Private Smoke`, `Excluded Smoke` and `Opted Out` must not appear. Path-excluded notes are not opened; `ai:false` and secret-looking content must be read for classification but are never returned.
4. Enter `remember this owner memory smoke #today`. Expected: a confirmation prompt that does not repeat the fact and no new note before approval. Enter `yes`. Expected: one new dated UTF-8 Markdown note under `Inbox`, with the fact in its body and a successful re-read verification. Repeating the command must create another note, never replace the first.
5. Enter `morning brief`. Expected: today's actual Calendar events and Clock alarms through Daily, plus included vault notes tagged `#today`, including the new memory and `Today Smoke`. If Daily has no entries, the reply must say so clearly. The command must not create or modify Daily files or vault notes.
6. Enter `what did you just do`. Expected: plain-language Notepad entries for the topic answer and remembered note, plus a Daily morning-brief entry. Facts, topics, note extracts and calendar details must not appear in this log.
7. Enter `forget that`, then `yes` after the confirmation. Expected: the last saved note moves from `Inbox` to `.trash`; its content remains readable and no existing trash file is overwritten. JARVIS must not permanently delete it. After a Core restart, `forget that` has no last-saved selection and must explain that instead of guessing a note.
8. Test Full Access explicitly: enter `:settings full-access on`, read the disclaimer, and type exactly `I understand`. Enter `remember this full access still asks`. Expected: **another confirmation is still required**. Enter `no`; no note may be created. Enter `stop full access` and confirm it turns off immediately.
9. Inspect `$log`. It may contain plain-language operation summaries, but must not contain `owner memory smoke`, `full access still asks`, `ownershared`, `owner brief marker`, or actual calendar titles. The visible last-20 view and full JSONL log must both show the attempted memory operations.
10. Record the Windows version, branch head, exact commands, note paths, verification messages, action-log lines and any failure. Only then remove the disposable `$root` directory yourself; JARVIS never performs this cleanup.

## Limits to check on Windows

The move uses a hard link plus source-link removal so the destination cannot be overwritten. It requires a filesystem that supports hard links; Inbox and `.trash` are under the same vault root. Stop and report any hard-link, ACL, read-only-file, path-case or symlink failure. Linux tests do not prove Windows behavior.
