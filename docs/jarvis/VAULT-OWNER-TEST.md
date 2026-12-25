# JARVIS read-only vault owner test

**Status: UNRUN on the owner PC. Nothing ran on Windows.** The automated evidence is from the Linux container only. No Windows executable, MSVC check, Notepad UI, vault integration, audio, GPU or owner-hardware test was run.

## What to expect

`ask my vault <query>` searches only the existing absolute directory passed with `--vault-root`. It reads `.md` and `.markdown` files directly; it does not open Notepad's read/write vault cache, create an index, or use network APIs. Hidden entries and symlinks are skipped. Matching is case-insensitive and requires every query term. Answers list the first Markdown H1 (or filename) and vault-relative path as sources, not note bodies.

The scanner is bounded to 512 query characters, 20 results, 32 directory levels, 4,096 notes and 4 MiB per note. Invalid UTF-8, oversized notes and excessive vault bounds fail visibly rather than silently returning a partial result.

## Owner-PC steps (not executed here)

Use a disposable vault first, not private notes.

1. Open PowerShell in the `LyfeOS` checkout and select `vibe/main`.
2. Create two smoke notes and one hidden note:

   ```powershell
   $vault = "$env:USERPROFILE\Documents\JARVIS Vault Smoke"
   New-Item -ItemType Directory -Force $vault
   New-Item -ItemType Directory -Force "$vault\projects"
   @"# Alpha Plan
   lantern owner smoke
   "@ | Set-Content -Encoding utf8 "$vault\alpha.md"
   @"# Beta Notes
   lantern second source
   "@ | Set-Content -Encoding utf8 "$vault\projects\beta.markdown"
   @"# Hidden Note
   lantern must not appear
   "@ | Set-Content -Encoding utf8 "$vault\.hidden.md"
   ```

3. Snapshot file hashes and all entries, including directories, outside the vault:

   ```powershell
   $beforeHashes = Get-ChildItem -Recurse -Force -File $vault | ForEach-Object {
     [pscustomobject]@{ Path = $_.FullName; Hash = (Get-FileHash $_.FullName).Hash }
   }
   $beforeEntries = Get-ChildItem -Recurse -Force $vault | ForEach-Object {
     "$($_.PSIsContainer)`t$($_.FullName)"
   }
   ```

4. Start Core with explicit read-only vault and metadata roots:

   ```powershell
   cd apps\jarvis
   cargo run --locked --bin jarvis -- --vault-root $vault --allow-root $vault
   ```

5. Enter `ask my vault lantern`. Expected: a completed read-only turn with **Sources:** `Alpha Plan (alpha.md)` and `Beta Notes (projects/beta.markdown)`. `Hidden Note` must not appear, and no confirmation prompt is expected.
6. Enter `what did you just do`. Expected: a line beginning `[Notepad] vault search completed.`
7. Enter `file info $vault\alpha.md` using the actual expanded absolute path, then `what did you just do`. Expected: an `[Explorer] file metadata completed.` entry. Search, Monitor, Settings and Network labels are covered by Linux fixtures; no operational Settings or Network integration is claimed.
8. Enter `:quit`, then compare the vault with its snapshot:

   ```powershell
   $afterHashes = Get-ChildItem -Recurse -Force -File $vault | ForEach-Object {
     [pscustomobject]@{ Path = $_.FullName; Hash = (Get-FileHash $_.FullName).Hash }
   }
   $afterEntries = Get-ChildItem -Recurse -Force $vault | ForEach-Object {
     "$($_.PSIsContainer)`t$($_.FullName)"
   }
   Compare-Object $beforeHashes $afterHashes -Property Path,Hash
   Compare-Object $beforeEntries $afterEntries
   ```

   Expected: both comparisons produce no output. Any changed hash, new cache/index file or new directory is a failure; stop and report it.

9. Remove the disposable vault only after recording the result:

   ```powershell
   Remove-Item -Recurse -Force $vault
   ```

## Owner report

Record the Windows version, branch head, exact commands, answer sources, action-log lines and both comparison results. Without that owner run, Windows behavior remains unverified; the Linux tests do not prove Windows path, symlink, Notepad UI or owner-vault behavior.
