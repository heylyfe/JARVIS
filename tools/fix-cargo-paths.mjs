#!/usr/bin/env node
// Rewrites relative `path = "..."` dependency entries in Cargo.toml files for
// the JARVIS repo layout. The code was copied from LyfeOS (branch vibe/main),
// where crates lived under apps/, services/, crates/ and third_party/. Here
// they live under echo/, jarvis/ and shared/.
//
// Run from anywhere:  node tools/fix-cargo-paths.mjs
// The script is safe to run again. A path that already points to a crate
// directory in this repo is left as it is.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

// New root in this repo -> the same folder in LyfeOS (vibe/main).
const LAYOUT = {
  // Echo
  'echo/apps/desktop-agent': 'apps/desktop-agent',
  'echo/third_party/echo-gate': 'third_party/echo-gate',

  // Jarvis
  'jarvis/apps/jarvis': 'apps/jarvis',
  'jarvis/apps/jarvis-host': 'apps/jarvis-host',
  'jarvis/apps/jarvis-pill': 'apps/jarvis-pill',
  'jarvis/apps/jarvis-voice-bridge': 'apps/jarvis-voice-bridge',
  'jarvis/apps/resource-engine-jarvis': 'apps/resource-engine-jarvis',
  'jarvis/services/voice': 'services/voice',
  'jarvis/services/voice-espeak': 'services/voice-espeak',
  'jarvis/services/voice-tinyasr': 'services/voice-tinyasr',
  'jarvis/services/voice-transcribe': 'services/voice-transcribe',

  // Shared LyfeOS crates
  'shared/apps/settings': 'apps/settings',
  'shared/apps/notifications': 'apps/notifications',
  'shared/apps/resource-engine': 'apps/resource-engine',
  'shared/apps/resource-engine-bench': 'apps/resource-engine-bench',
  'shared/apps/daily-core': 'apps/daily-core',
  'shared/apps/automation/macros': 'apps/automation/macros',
  'shared/apps/workspaces': 'apps/workspaces',
  'shared/apps/audio': 'apps/audio',
  'shared/apps/session': 'apps/session',
  'shared/apps/weather': 'apps/weather',
  'shared/apps/notepad': 'apps/notepad',
  'shared/apps/network': 'apps/network',
  'shared/apps/backgrounds': 'apps/backgrounds',
  'shared/apps/setup/launcher': 'apps/setup/launcher',
  'shared/crates/hotkeys': 'crates/hotkeys',
  'shared/crates/design-tokens': 'crates/design-tokens',
  'shared/crates/ai-cli': 'crates/ai-cli',
  'shared/crates/clipboard-config': 'crates/clipboard-config',
  'shared/crates/screenshot-config': 'crates/screenshot-config',
  'shared/crates/syntax-highlight': 'crates/syntax-highlight',
};

const SKIP_DIRS = new Set(['target', 'node_modules', '.git']);

// A dependency line with an inline table that has a `path` key, for example:
//   settings = { path = "../../crates/settings" }
// Lines such as `path = "src/lib.rs"` (no braces) are left alone.
const DEP_PATH_RE =
  /^(\s*[A-Za-z0-9_.-]+\s*=\s*\{[^}]*\bpath\s*=\s*")([^"]+)("[^}]*\}\s*(?:#.*)?)$/;

function walkCargoDirs(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (SKIP_DIRS.has(entry.name)) continue;
      walkCargoDirs(path.join(dir, entry.name), out);
    } else if (entry.isFile() && entry.name === 'Cargo.toml') {
      out.push(dir);
    }
  }
  return out;
}

const oldToNew = new Map();
const newToOld = new Map();
let setupErrors = 0;

for (const [newRoot, oldRoot] of Object.entries(LAYOUT)) {
  const absRoot = path.join(ROOT, newRoot);
  if (!fs.existsSync(absRoot)) {
    console.error(`Missing folder: ${newRoot}`);
    setupErrors++;
    continue;
  }
  for (const crateDir of walkCargoDirs(absRoot)) {
    const rel = path.relative(absRoot, crateDir).split(path.sep).join('/');
    const newDir = rel ? `${newRoot}/${rel}` : newRoot;
    const oldDir = rel ? `${oldRoot}/${rel}` : oldRoot;
    oldToNew.set(oldDir, newDir);
    newToOld.set(newDir, oldDir);
  }
}

let rewritten = 0;
let kept = 0;
let filesChanged = 0;
let errors = setupErrors;

for (const newDir of [...newToOld.keys()].sort()) {
  const oldDir = newToOld.get(newDir);
  const cargoPath = path.join(ROOT, newDir, 'Cargo.toml');
  const lines = fs.readFileSync(cargoPath, 'utf8').split('\n');
  let changed = false;

  const next = lines.map((line) => {
    const match = line.match(DEP_PATH_RE);
    if (!match) return line;
    const [, prefix, rel, suffix] = match;

    // Already points at a crate in this repo: leave it as it is.
    const resolvedNow = path.posix.normalize(path.posix.join(newDir, rel));
    if (fs.existsSync(path.join(ROOT, resolvedNow, 'Cargo.toml'))) {
      kept++;
      return line;
    }

    // Resolve the path as it was in LyfeOS, then map it to the new layout.
    const oldTarget = path.posix.normalize(path.posix.join(oldDir, rel));
    const newTarget = oldToNew.get(oldTarget);
    if (!newTarget) {
      errors++;
      console.error(`${newDir}/Cargo.toml: cannot resolve path "${rel}" (LyfeOS path ${oldTarget})`);
      return line;
    }

    let newRel = path.posix.relative(newDir, newTarget);
    if (!newRel.startsWith('.')) newRel = `./${newRel}`;
    rewritten++;
    changed = true;
    return `${prefix}${newRel}${suffix}`;
  });

  if (changed) {
    fs.writeFileSync(cargoPath, next.join('\n'));
    filesChanged++;
  }
}

console.log(
  `Cargo path fix: ${rewritten} rewritten, ${kept} already valid, ` +
    `${filesChanged} files changed, ${errors} errors.`,
);

if (errors > 0) process.exit(1);
