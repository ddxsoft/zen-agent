# v0.20.3 — TUI/CLI Reliability Fixes

Approved on 2026-10-06. Implementation is sequential in the primary workspace on master, without subagents. Cargo stays at 0.20.0-alpha.1. Formal release is outside this task; release_ready=false.

- [Design](../../superpowers/specs/2026-10-06-v0.20.3-tui-cli-reliability-design.md)
- [Implementation plan](../../superpowers/plans/2026-10-06-v0.20.3-tui-cli-reliability-implementation-plan.md)
- [Progress and verification](progress.md)
- [Operator guide](operator-guide.md)

| Stage | Tasks | State |
| --- | --- | --- |
| M1 Correctness | TC01–TC05 | Complete |
| M2 Request and stream lifecycle | TC06–TC07 | Complete |
| M3 Performance and presentation | TC08–TC09 | Complete |

Development complete=true. Final affected-package regression: 134 test targets, 987 passed, 0 failed, 4 manual helpers ignored. Workspace formatting and diff checks passed. See [verification evidence](progress.md) for the command, repairs and limits.
