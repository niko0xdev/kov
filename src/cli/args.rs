use crate::install::{HostTarget, InstallScope, SetupHost};
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "kov",
    version,
    about = "Kov — Task Contract & Deterministic Gatekeeper"
)]
pub struct Cli {
    /// Explicit task identifier
    #[arg(long, global = true)]
    pub task: Option<String>,

    /// Emit machine-readable JSON on stdout
    #[arg(long, global = true)]
    pub json: bool,

    /// Emit human-readable text on stdout
    #[arg(long, global = true)]
    pub human: bool,

    /// Requested CLI protocol version
    #[arg(long, global = true, default_value = "1.0")]
    pub protocol_version: String,

    /// Explicit workspace directory (defaults to current directory)
    #[arg(long, global = true)]
    pub workspace: Option<PathBuf>,

    /// Optimistic concurrency expected task revision
    #[arg(long, global = true)]
    pub expected_revision: Option<u64>,

    /// Idempotency key for mutating agent operations
    #[arg(long, global = true)]
    pub idempotency_key: Option<String>,

    /// Optional protected repository policy YAML/JSON file
    #[arg(long, global = true)]
    pub policy: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Initialize a new Kov task in the repository
    Init(InitArgs),
    /// Manage task attachment
    Task(TaskCmd),
    /// Pure read-only query returning the next valid SDLC action
    Next,
    /// Manage SDLC phase lifecycle
    Step(StepCmd),
    /// Manage human feedback
    Feedback(FeedbackCmd),
    /// Author, check, show, or diff task contracts
    Contract(ContractCmd),
    /// Record local human sign-off on the exact checked contract digest
    Sign(SignArgs),
    /// Import an approval record from an external approval authority
    Approval(ApprovalCmd),
    /// Record a clean committed candidate checkpoint
    Checkpoint(CheckpointArgs),
    /// Execute scope checks, negative controls, and deterministic gates
    Gate(GateArgs),
    /// Validate and record an independent judge verdict
    Judge(JudgeCmd),
    /// List open and historical verification findings
    Findings(FindingsCmd),
    /// Evaluate local readiness, export evidence, and compute delivery action
    Finish,
    /// Synchronize observed SCM PR and trusted check status
    Delivery(DeliveryCmd),
    /// Evaluate merge eligibility and request protected queue entry
    Merge(MergeCmd),
    /// Inspect task state, progress, limits, and blockers
    Status(StatusArgs),
    /// Generate human-readable and machine-readable audit reports
    Report(ReportArgs),
    /// Propose a contract amendment
    Amend(AmendCmd),
    /// Suspend active task execution
    Suspend(ControlReasonArgs),
    /// Cancel task execution permanently
    Cancel(ControlReasonArgs),
    /// Resume a suspended, blocked, or circuit-broken task
    Resume(ResumeArgs),
    /// Fast-path host lifecycle hooks
    Hook(HookCmd),
    /// Set up Kov skills for a coding agent
    Setup {
        host: SetupHost,
    },
    /// Install embedded Kov skills and host plugins
    Install(InstallArgs),
    /// Remove Kov-owned host skills and plugins
    Uninstall(InstallArgs),
    /// Inspect host capabilities, Git, runners, and local task health
    Doctor,
    /// Export versioned JSON schemas
    Schema(SchemaCmd),
}

#[derive(Debug, Args)]
pub struct InitArgs {
    pub task_id: String,
    #[arg(long)]
    pub worktree: bool,
}

#[derive(Debug, Args)]
pub struct TaskCmd {
    #[command(subcommand)]
    pub action: TaskSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum TaskSubcmd {
    Attach {
        #[arg(long, default_value = "cli")]
        host: String,
        #[arg(long, default_value = "default")]
        session_ref: String,
    },
}

#[derive(Debug, Args)]
pub struct StepCmd {
    #[command(subcommand)]
    pub action: StepSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum StepSubcmd {
    Begin {
        phase: CliPhase,
    },
    Submit {
        phase: CliPhase,
        #[arg(long)]
        input: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliPhase {
    Intake,
    Analyze,
    Research,
    Plan,
    Critique,
    Feedback,
    Build,
    Repair,
}

#[derive(Debug, Args)]
pub struct FeedbackCmd {
    #[command(subcommand)]
    pub action: FeedbackSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum FeedbackSubcmd {
    Add {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        invalidates: Option<CliPhase>,
    },
}

#[derive(Debug, Args)]
pub struct ContractCmd {
    #[command(subcommand)]
    pub action: ContractSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum ContractSubcmd {
    Draft {
        #[arg(long)]
        file: PathBuf,
    },
    Check,
    Show {
        #[arg(long)]
        revision: Option<u64>,
    },
    Diff {
        #[arg(long)]
        from: u64,
        #[arg(long)]
        to: u64,
    },
}

#[derive(Debug, Args)]
pub struct SignArgs {
    #[arg(long)]
    pub local: bool,
    #[arg(long)]
    pub yes: bool,
    #[arg(long, default_value = "local-human")]
    pub approver: String,
}

#[derive(Debug, Args)]
pub struct ApprovalCmd {
    #[command(subcommand)]
    pub action: ApprovalSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum ApprovalSubcmd {
    Import {
        #[arg(long)]
        file: PathBuf,
    },
}

#[derive(Debug, Args)]
pub struct CheckpointArgs {
    #[arg(long)]
    pub commit: String,
}

#[derive(Debug, Args)]
pub struct GateArgs {
    #[arg(long)]
    pub ci: bool,
    #[arg(long)]
    pub receipt_key_file: Option<PathBuf>,
    #[arg(long, default_value = "ci-verifier")]
    pub issuer_id: String,
    #[arg(long, default_value = "local-run")]
    pub ci_run_ref: String,
}

#[derive(Debug, Args)]
pub struct JudgeCmd {
    #[command(subcommand)]
    pub action: JudgeSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum JudgeSubcmd {
    Record {
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        ci: bool,
    },
}

#[derive(Debug, Args)]
pub struct FindingsCmd {
    #[command(subcommand)]
    pub action: FindingsSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum FindingsSubcmd {
    List,
}

#[derive(Debug, Args)]
pub struct DeliveryCmd {
    #[command(subcommand)]
    pub action: DeliverySubcmd,
}

#[derive(Debug, Subcommand)]
pub enum DeliverySubcmd {
    Sync {
        #[arg(long)]
        pr: Option<String>,
        #[arg(long)]
        observation_file: Option<PathBuf>,
    },
}

#[derive(Debug, Args)]
pub struct MergeCmd {
    #[command(subcommand)]
    pub action: MergeSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum MergeSubcmd {
    Request {
        #[arg(long)]
        observation_file: Option<PathBuf>,
        #[arg(long)]
        integrated_head: Option<String>,
        #[arg(long)]
        target_parent: Option<String>,
        #[arg(long)]
        ci: bool,
    },
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    #[arg(long)]
    pub short: bool,
}

#[derive(Debug, Args)]
pub struct ReportArgs {
    #[arg(long)]
    pub out_dir: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct AmendCmd {
    #[command(subcommand)]
    pub action: AmendSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum AmendSubcmd {
    Propose {
        #[arg(long)]
        input: PathBuf,
    },
}

#[derive(Debug, Args)]
pub struct ControlReasonArgs {
    #[arg(long, default_value = "requested by operator")]
    pub reason: String,
}

#[derive(Debug, Args)]
pub struct ResumeArgs {
    #[arg(long, default_value = "authorized resume")]
    pub reason: String,
    #[arg(long, default_value_t = 0)]
    pub extra_iterations: u64,
    #[arg(long, default_value_t = 0)]
    pub extra_minutes: u64,
}

#[derive(Debug, Args)]
pub struct HookCmd {
    #[command(subcommand)]
    pub kind: HookSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum HookSubcmd {
    PreEdit,
    OnStop,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliScope {
    User,
    Project,
}

impl From<CliScope> for InstallScope {
    fn from(s: CliScope) -> Self {
        match s {
            CliScope::User => InstallScope::User,
            CliScope::Project => InstallScope::Project,
        }
    }
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    #[arg(long)]
    pub claude: bool,
    #[arg(long)]
    pub codex: bool,
    #[arg(long)]
    pub pi: bool,
    #[arg(long, value_enum, default_value_t = CliScope::User)]
    pub scope: CliScope,
    #[arg(long)]
    pub dry_run: bool,
}

impl InstallArgs {
    pub fn selected_hosts(&self) -> Vec<HostTarget> {
        let mut h = Vec::new();
        if self.claude {
            h.push(HostTarget::Claude);
        }
        if self.codex {
            h.push(HostTarget::Codex);
        }
        if self.pi {
            h.push(HostTarget::Pi);
        }
        h
    }
}

#[derive(Debug, Args)]
pub struct SchemaCmd {
    #[command(subcommand)]
    pub action: SchemaSubcmd,
}

#[derive(Debug, Subcommand)]
pub enum SchemaSubcmd {
    Export {
        #[arg(long, default_value = "schemas")]
        out: PathBuf,
    },
}
