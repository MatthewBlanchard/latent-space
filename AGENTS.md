# Latent Space

## Pull requests

- GitHub `MatthewBlanchard/latent-space` is authoritative. Fetch its `main` before editing. The shared checkout calls the remote `github`. A fresh clone normally uses `origin`.
- Keep one focused branch per change in the assigned worktree. Check status, existing PRs and the merge base first. Preserve other threads’ edits. If a checkout has unrelated history, start from the fetched public base and apply only reviewed changes. Never publish private ancestry, saves, secrets or personal addresses.
- Push the feature branch explicitly and open a GitHub PR. Register it in T3 when available. Use a draft for incomplete work. Update the same PR for follow-ups. Use the parent PR branch as base for dependent changes and retarget after the parent merges.
- Include the user-visible change, tests run, limitations and relevant performance evidence. Review the diff against the intended base and resolve conflicts and review comments before merging. Merge through GitHub, then fetch and fast-forward clean local main. Never push to main directly or merge local work into the shared main checkout.
- See [Contributing](CONTRIBUTING.md) for commands.

## Pre-release saves are disposable

Agentic Space is unreleased. Keep one current set of gameplay rules. When a change breaks local development saves, delete the incompatible saves and their SQLite side files after stopping any writers. Skip save migrations, compatibility flags and old-save handoff notes. Preserve durability, retry safety and restart recovery within the current build.

## Performance is a core design constraint

Target **10,000 active pilots and 100 concurrent players on one VPS for at most US$30/month**. The primary benchmark assigns each player 100 pilots in their own Org and one subscribed SDK connection. Verify capacity with the 24-hour mixed workload in the README, including storage and outbound transfer costs. Every major gameplay system must justify its CPU, memory, storage and network costs before it is considered complete.

- Add or extend a repeatable benchmark that exercises the feature. Compare release builds on the same hardware and filesystem with identical inputs, seeds, pilot counts, connection patterns and subscriber counts. Verify equivalent gameplay outcomes for unchanged behavior.
- Report server CPU seconds alongside elapsed time, peak memory, database writes and growth, network bytes, latency percentiles and backlog. Identify any unmeasured costs. Report throughput by activity so a change in workload mix cannot hide a regression.
- Keep full durability, retry safety and recovery guarantees enabled. Never trade acknowledged progress, cargo or credits for speed. Test failure and restart paths when changing persistence.
- Measure synchronized bursts separately from paced traffic. Count active pilots, connections and subscribers separately. Keep missed targets visible. Investigate material regressions and document the gameplay benefit of any added cost.
- Prefer work triggered by events. Keep idle pilots and systems cheap. Check how costs grow with fleet size, queue length and subscriber count.

Use the [release targets](docs/design.md#speed-and-reliability-at-10000-concurrent-pilots) and [benchmark commands and measurements](docs/benchmarks.md#real-time-pilot-benchmark). The current short trip with one observer is a baseline for that workload only. Sustained mixed activity, fleet combat, economic simulation and broad event delivery need their own evidence.

## Justify serialization on hot paths

Compare repeated JSON or binary encoding against keeping a wire-ready representation and sharing encoded snapshots or deltas. Measure CPU, allocations, retained memory, invalidation and copying costs, payload bytes and latency at realistic update rates and subscriber counts. Include zero subscribers, reconnects and replay. Prefer encoding once per distinct update when it pays off. Keep private data scoped to its audience and publish only after commit.

## The SDK owns synchronization

Keep ordinary gameplay code focused on decisions and commands. The SDK handles shared subscriptions, snapshots, deduplication, local state, reconnects and recovery. Avoid hidden network calls in property reads. Expose freshness and meaningful failures without requiring polling. Verify the [shared fleet state acceptance test](docs/design.md#shared-fleet-state) when implementing SDKs.
