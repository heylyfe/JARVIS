# JARVIS Full Access boundary and runbook

Status: local Linux-tested Core policy and wake-pill marker. **Nothing ran on Windows for this branch.** No graphical Settings control, protected-system tool, administrator capability, firewall capability, or running Core-to-pill integration is claimed.

## Safe default and enablement

Full Access is off in the default builder and is forced off every time a new Core is built, even when an acceptance record exists. Enablement is per process. Existing tool allowlists, write/launch switches, canonical roots, path checks, and destructive-action refusals remain in force; Full Access only bypasses routine per-action confirmation after acceptance.

The text Settings surface requires two explicit absolute paths whose parent directories already exist:

```bash
cargo run --locked --bin jarvis -- \
  --allow-root /absolute/user-folder \
  --enable-write \
  --enable-launch \
  --full-access-settings /absolute/private/full-access-settings.json \
  --action-log /absolute/private/full-access-actions.jsonl
```

At the interactive prompt:

```text
:settings full-access on
I understand
```

`:settings full-access status` shows the current mode, disclaimer version, recorded acceptance, and log path. `:settings full-access off` and `:stop-full-access` are immediate-off commands. Only the Settings command or a Settings host calling `request_full_access` can open the disclaimer; ordinary typed or spoken `turn on full access` chat does not. Spoken or typed `stop full access` still turns the mode off immediately.

The required disclaimer is exactly:

> JARVIS can change files, settings and run programs without asking each time; mistakes can lose data; the user is responsible; it can be turned off at any time.

Any response other than exact, case-sensitive typed `I understand` leaves Full Access off. A spoken or transcribed acceptance is explicitly rejected; only the typed Settings response can enable the mode. A cancelled token blocks enablement and acceptance; only the stop command deliberately bypasses cancellation and pending-confirmation checks.

The versioned Settings JSON records the key `jarvis.full_access`, acceptance Unix timestamp, UTC date, and disclaimer version. The version is an FNV-1a hash of the exact disclaimer text, so editing the text changes the version and marks the old acceptance as changed. This hash is change detection, not a signature or tamper-proof consent proof. Every enable requires the phrase again; a saved acceptance never auto-enables a restart.

## Routine and protected actions

Full Access extends the daily-safety `ActionRequest`/`PendingAction` flow; it does not replace `confirm`, `deny`, or typed/final-transcript `yes`/`no`. Routine tools can skip per-action confirmation only while Full Access is on. Manual memory, resource and standby commands still create and confirm daily-safety pending actions. Model-visible confirmation metadata is updated to match the active policy, but model text cannot change risk or permission. Tool approval revalidates both current policy and the pending action's risk.

These categories always require a new separate explicit confirmation on every call, including in Full Access:

- Windows Defender and Windows Updates.
- Secure Boot and TPM.
- Drivers, Microsoft Store, Xbox, and anti-cheat.
- Deletion outside the user's explicitly allowed own folders.
- Admin, elevated, or otherwise privileged actions.
- Network firewall changes.

`ActionRisk` is trusted tool-trait metadata, not model input or a replacement for `ActionClass`. `ActionRisk::for_setting` classifies common protected Settings keys, and `deletion_risk` canonicalizes the target and roots and fails closed as outside-user deletion on errors. Existing policy may deny an action outright rather than merely requesting confirmation. No production protected-system, outside-delete, admin, or firewall tool is registered in this prototype; scripted local tools test the enforcement boundary without claiming those integrations exist.

## Action journal and undo

While Full Access is on, tool outcomes, protected requests and denials, confirmed memory/resource changes, mode changes, and undo outcomes are appended to the explicit JSON Lines log. Each entry has an ID, UTC timestamp/date, plain-language summary, outcome, and optional structured undo record. While Full Access is active, or when no newer audit actions exist, `:actions`, `:log`, and `what did you just do` show at most the persistent journal's newest 20 entries, newest first. Newer safe-mode audit actions remain visible after stop or restart; otherwise the daily-safety bounded audit view remains unchanged. The disk file is append-only and is not rotated or truncated by Core.

Log files can contain paths and other action details. New files request mode `0600` on Unix; keep them in a user-only directory. There is no encryption or multi-process append locking. Ordinary conversation and action-log queries are not journal actions. If an append fails, Core turns Full Access off and reports that the last action result may be uncertain; a side effect is never rolled back or hidden.

`undo last action` and `:undo` consider only the latest journal entry. They never skip an irreversible or already-undone entry to reach an older action. The sole implemented reversible record is a verified JARVIS-created folder:

1. Re-resolve the recorded canonical path inside the current allowed roots and reject links or identity changes.
2. Require that it is still a directory and completely empty.
3. Remove only that empty directory with `remove_dir`, never recursive deletion.
4. Append an undo entry. A second undo does not alter an older action.

This is not a general filesystem transaction or proof against every external replacement race. Launching, settings changes, memory changes, and other current actions have no undo record.

## Immediate off and wake-pill marker

Spoken or typed `stop full access` disables the registry bypass, clears the disclaimer prompt, and cancels any pending action before cancellation or model routing. Emergency stop also disables Full Access. The mode remains off for that process and every later process starts off.

`PillModel::set_full_access` drives a red exclamation marker in `PillFrame`. A small static marker remains visible while the pill would otherwise be hidden; normal wake states carry the marker too. JARVIS-disabled and presence-suppressed states still hide everything. The host must call the setter from `JarvisCore::full_access_enabled()` and redraw after changes. The existing pill is not wired into a running Core, and no Windows overlay result is claimed.

See [verification evidence](VERIFICATION.md) for actual Linux commands and results.
