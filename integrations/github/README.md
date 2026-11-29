# Kov Protected GitHub CI Integration

This directory provides the reference protected CI integration (§15.3) separating:
1. **Untrusted candidate execution** (`candidate-gate`): checks out the PR/merge_group candidate SHA without signing, approval, or merge secrets, and runs the pinned `kov` binary against the protected policy from the base/default branch.
2. **Trusted merge verification & status publication** (`trusted-merge-gate`): evaluates the 13-term conjunctive `MergeGate` predicate (`kov merge request --ci`) against independently fetched approvals, protected branch/merge-queue controls, and signed `TrustedAttested` receipts.

## Required Repository Settings Before Enabling `auto_merge`
- Enable GitHub Branch Protection / Rulesets on `main` requiring status checks from `Kov Protected Merge Gate` and disallowing force-push or bypasses.
- Enable GitHub Merge Queue (`merge_group` events) so integrated merge candidates are verified sequentially on exact `merge_group.head_sha`.
- Store approver, reviewer, and CI receipt Ed25519 public keys in the protected `policies/strict-ci-policy.yaml` on the default branch (never read policy from the candidate PR).
- Keep Ed25519 private signing keys outside the `candidate-gate` sandbox job.
