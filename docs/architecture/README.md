# Kov architecture

Kov ships as one Rust package with a library and a CLI. The host agent owns planning and implementation. The CLI command service loads the task and policy, coordinates I/O, and passes events to a pure reducer. The reducer computes valid transitions and reports the next action.

## Components

```mermaid
flowchart LR
    User["Human or host agent"] -->|"Commands and JSON"| CLI["CLI command service"]
    CLI --> Contract["Contract and approval validation"]
    CLI --> State["Task reducer and next action"]
    CLI --> Gate["Scope, dependencies, and gate runner"]
    Gate --> Git["Git candidate and disposable checkout"]
    Gate --> Evidence["Receipts and obligation ledger"]
    CLI --> Store["SQLite state and SHA-256 artefacts"]
    Evidence --> Store
    Store -.->|"Hook cache projection"| Hook["Host hook"]
```

The command service lives in [`src/cli`](../../src/cli/). Contract validation and approval live in [`src/contract`](../../src/contract/), task transitions in [`src/state`](../../src/state/), and Git operations in [`src/scm`](../../src/scm/). The [persistence and migrations reference](../architecture-and-migrations.md) describes what lives under `.kov/`.

## Task lifecycle

The diagram shows the main path for a local task with delivery set to `local_only`. Each transition depends on the current state and inputs. Use `kov next` to determine the next valid action, including amendment or recovery paths.

```mermaid
flowchart TD
    Plan["Intake, analysis, research, plan, and critique"] --> Review["Human feedback and contract check"]
    Review --> Approval["WAIT_APPROVAL · review the checked digest"]
    Approval -->|"Human confirms"| Build["Build and checkpoint a clean commit"]
    Build --> Gate{"Deterministic gates"}
    Gate -->|"Failure with budget remaining"| Repair["Repair and commit"]
    Repair --> Build
    Gate -->|"Required checks pass"| ReviewRequired{"Independent judge required?"}
    ReviewRequired -->|"Yes"| Judge["Record a passing verdict"]
    ReviewRequired -->|"No"| Finish["Finish and export evidence"]
    Judge --> Finish
    Finish --> Done["LOCAL_DONE"]
```

If progress stops, inspect the task state, findings, and remaining budget. A contract amendment can require a new check and approval. See the [getting started guide](../getting-started.md) for the commands.

## Candidate verification and evidence

```mermaid
sequenceDiagram
    participant Host as Operator or host agent
    participant CLI as Kov CLI
    participant Store as Task store
    participant Git as Git and gate runner
    Host->>CLI: Checkpoint committed candidate
    CLI->>Git: Resolve commit, tree, and baseline ancestry
    CLI->>Store: Record candidate and subject
    Host->>CLI: Run gate
    CLI->>Store: Revalidate approval with active policy and reserve attempt
    CLI->>Git: Check scope and dependencies against baseline
    opt Scope and dependencies pass
        CLI->>Git: Run configured negative controls and checks
        Git-->>CLI: Results from disposable checkouts
    end
    CLI->>Store: Record evidence and finalise attempt
    CLI-->>Host: Gate outcome and next action
    Host->>CLI: Finish after required checks and review pass
    CLI->>Store: Read current evidence and export reports
    CLI-->>Host: Local readiness and delivery outcome
```

The verification subject digest binds the contract digest, policy digest, candidate commit, and candidate tree. Receipts also carry the repository ID, base commit, task ID, and contract revision. A replacement candidate needs evidence for its own subject. The ledger maps current checks and judge results to the contract's obligations.

The [gate runner](../../src/gate/runner.rs) controls the subprocess environment, bounds output, and terminates the process group or job object on timeout. Candidate execution in protected CI needs its own isolation and credential boundaries.

`kov finish` exports local evidence. Protected delivery also requires authenticated approval, trusted receipts, and evidence of the repository and queue controls. The [GitHub integration guide](../../integrations/github/README.md) describes the trust boundary and what must be wired up before enabling automatic merge.

For rationale and residual risks, see the [threat model](../m0-compatibility-and-threat-model.md). For a full CLI integration example with a simulated protected verifier and SCM observations, see the [end-to-end test](../../tests/vertical_slice_e2e.rs).
