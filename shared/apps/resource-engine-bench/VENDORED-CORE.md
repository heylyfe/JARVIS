# Policy-core dependency (vibe/main)

On `vibe/main` the bench uses the single canonical copy of the policy core, `apps/resource-engine` (PR #29), through the path dependency `resource-engine = { path = "../resource-engine" }`.

PR #31 was branched from `main`, where PR #29 is not merged, so it shipped an exact snapshot of `apps/resource-engine` at commit `397c18bbd0ebf69e781a47e74d7462b5688676e0` under `vendor/resource-engine`. Before removing that snapshot on `vibe/main`, `diff -r apps/resource-engine apps/resource-engine-bench/vendor/resource-engine` reported no differences, so the bench builds against identical code. If PR #29's core changes, the bench now picks the change up directly; there is no second copy to keep in sync.
