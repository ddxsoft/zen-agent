# Default skill UI implementation plan

**Goal:** Enable the stable skill UI by default and retain a read-only compatibility view for older or disabled services.

**Architecture:** Keep the existing service capability flag and explicit false override. Default all service entry points to true. Generate no mutation intents in the compatibility catalog and remove its legacy activation path. New attachment continues through review; current session removal continues through the new UI.

**Constraints:** Preserve the existing layout and startup-script changes. Do not change skill RPC compatibility or existing session attachments. Do not deploy or restart runtime binaries without a build.

- [x] Add regression coverage for read-only compatibility, reviewed attachment and direct removal; change service config expectations to default-on.
- [x] Run the compatibility activation regression before implementation: it failed because repeated Enter opened a legacy write confirmation.
- [x] Default service constructors to the new UI; remove compatibility mutations and obsolete effect handlers; display an explicit compatibility notice.
- [x] Run reducer and rendering regression tests, check formatting and review the final diff. Record any unexecuted service checks.

## Verification

- 58 existing reducer tests, 5 skill UI regressions and 10 operator rendering tests passed.
- Tests compiled the actual TUI library through a temporary harness under `target/tui-skill-verification`, excluding the service dev-dependency graph. The harness reused installed source copies at the locked dependency versions and capped dependency lints at warnings for the old winapi crate. Repository dependency manifests and lockfiles were not changed.
- Service config default/explicit-override test expectations and the typed gRPC compatibility-catalog assertion were updated, but these service-dependent suites were not executed. A full service test build was not attempted with only about 1.9 GiB left on the workspace drive.
- Release binaries were not rebuilt or deployed for this change. The running service already has the new UI explicitly enabled by the preceding startup-script change.
