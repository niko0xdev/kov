# Kov and protected GitHub CI

[`kov-verify.yml`](kov-verify.yml) illustrates how to separate candidate execution from trusted merge verification. It sits outside `.github/workflows/` and requires implementation and validation before it can serve as a required check.

| Stage | Responsibility |
| --- | --- |
| Candidate execution | Run gates on the exact pull request or `merge_group` candidate with policy and tooling from a trusted source. Keep signing, approval, and merge credentials out of the candidate environment. Treat uploaded results as candidate observations. |
| Trusted verification | Independently retrieve the approval and candidate-bound evidence, verify the protected policy and SCM controls, and publish the check result for the exact candidate SHA. Keep the signing keys outside the candidate stage. |

## Wiring required

- Provision an approved Kov binary and verify its checksum before use. Set up the task state and approval inputs that `kov gate` requires.
- Apply the protected policy from the base or default branch. Configure the repository binding and real Ed25519 public keys for approval, independent review, and receipt verification.
- Implement the trusted verifier step. The sample currently checks for the presence of `gate-result.json`. The verifier must authenticate its inputs and evaluate `kov merge request --ci` with trusted SCM observations and the integrated candidate and target parent.
- Configure protected branch rules and a merge queue with one pull request per group when required by policy. Require the trusted status for the exact `merge_group.head_sha`. Use deployment-specific SCM automation to act on an eligible decision.

`kov merge request` returns the eligibility decision and any failed predicates. Use `kov delivery sync` to record observed delivery status. A trusted pass is distinct from observing an actual merge.

For the local path, see [Getting started](../../docs/getting-started.md). For evidence binding and state transitions, see [Architecture](../../docs/architecture/README.md).
