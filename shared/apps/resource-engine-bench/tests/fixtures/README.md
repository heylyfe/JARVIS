# Recorded fixtures

`session.jsonl` is synthetic test data, not an owner-PC measurement and not evidence of sensor accuracy or performance.

Its 12 records exercise this sequence using the policy defaults of `apps/resource-engine`:

1. Initial `normal` at 0 ms.
2. `gaming` at 6,000 ms after five seconds of allowlisted exclusive-D3D evidence; `UnloadSpecialists` would fire.
3. `normal` at 22,000 ms after 15 seconds without game evidence; reload remains blocked by cooldown.
4. `pressure` at 27,000 ms after four seconds at 90% commit and 2 GiB available RAM; `UnloadAll` would fire.
5. `standby` at 49,000 ms when pressure recovery completes while the idle profile is active; `UnloadAll` would fire.
6. `normal` at 50,000 ms when the idle profile clears; reload remains blocked by cooldown.

The fixture includes explicit process identity for DXGI data, per-engine GPU values, foreground rectangles and QUNS, power, idle timing, and unknown-free numeric values so replay results are deterministic. Other tests clone these records to introduce unknown values and invalid evidence.
