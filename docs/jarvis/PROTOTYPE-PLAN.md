# JARVIS Core prototype plan

Status: owner-authorised isolated prototype. This plan implements the current request without changing the product gate in Handoff v3.

## Audited starting point

- `main` at `d763fa2` contains documentation only; there is no merged application code or JARVIS crate.
- Explorer at `origin/feature/explorer-p0p1` (`e176ddad`) has Win32 UI and file-operation modules, but no stable assistant-facing library API.
- Search at `origin/feature/search` (`1cd41bc`) has a typed, UI-independent `search_core` API and cancellable providers. It is not merged into `main`.
- Storage/Search live integration at `origin/feature/storage-search-live` (`dc870984`) has a versioned read-only `LYFE-STORAGE-FEED 1` contract. It is not merged into `main`.
- Monitor at `origin/feature/monitor-argus-launcher` (`d9842273`) contains launcher scripts and research, not a typed local Monitor library. Argus MCP is explicitly opt-in and must remain off until separately approved.
- No `Jarvis`, `Jarvis-voice`, or `vibe/jarvis-72h-baf63c` ref exists locally or on the remote. No uncommitted prior prototype files are present in this sandbox, so there are no such files to preserve or overwrite.
- Issue #12 records an earlier stopped prototype. The current owner message explicitly authorises this new v3-based prototype.

## Gate consequences and containment

Bypassing the completion gate means native app APIs may move, Windows behaviour is unverified, and Search/Monitor/Explorer cannot be described as operational integrations. The prototype therefore keeps those systems behind versioned ports, returns an explicit unavailable error when no adapter is connected, and uses clearly labelled synthetic adapters only in demonstrations and tests. Product integration still requires the Explorer, Monitor and Search gate plus owner testing.

## Implementation order

1. Define the voice contract and core boundaries.
2. Implement input processing, deterministic bilingual routing, bounded conversation context, strict model-output parsing and a model-provider/residency abstraction.
3. Implement typed tools, independent argument and path validation, policy checks, explicit confirmation, cancellation, postcondition verification and bounded audit events.
4. Add scoped file metadata/folder creation tools for a real local vertical slice. Add Search, Monitor and launcher ports without duplicating those applications.
5. Add a text CLI, synthetic demo adapters, automated security/router/resource tests and a reproducible benchmark binary.
6. Measure this Linux process only, document Windows and hardware verification gaps, then commit and push the isolated task branch.

## Non-goals for this prototype

No arbitrary shell, elevation, model download, cloud fallback, raw audio/screen retention, persistent service, autonomous workflow, GUI automation, or claim of Windows/AMD performance. No Explorer, Search or Monitor source is imported or rebranded.
