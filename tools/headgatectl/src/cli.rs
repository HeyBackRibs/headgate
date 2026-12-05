use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "headgatectl")]
#[command(
    about = "Deterministic policy, preflight, budget, and gate CLI for HeadGate code reviews"
)]
pub struct Cli {
    #[arg(long, global = true, value_name = "PATH")]
    pub github_output: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Clone, Debug, Subcommand)]
pub enum Command {
    Prepare,
    BudgetPlan {
        #[arg(long, default_value = "gate")]
        mode: String,
        #[arg(long, default_value = "unclassified")]
        risk_tier: String,
        #[arg(long, default_value_t = 0)]
        review_files: usize,
        #[arg(long, default_value_t = 0)]
        skipped_files: usize,
        #[arg(long, default_value_t = 0)]
        security_files: usize,
        #[arg(long, default_value_t = 0)]
        diff_lines: usize,
        #[arg(long, default_value_t = false)]
        has_go: bool,
        #[arg(long, default_value_t = false)]
        has_frontend: bool,
        #[arg(long, default_value = "{}")]
        resolved_features: String,
        #[arg(long, default_value = "")]
        min_complexity: String,
        #[arg(long, default_value = "anthropic")]
        provider: String,
        #[arg(long, default_value = "")]
        model_override: String,
    },
    Gate {
        #[command(subcommand)]
        command: GateCommand,
    },
    Preflight {
        #[arg(long = "path", value_name = "PATH")]
        paths: Vec<PathBuf>,
        #[arg(long, value_name = "PATH")]
        paths_file: Option<PathBuf>,
        #[arg(long, default_value_t = 5000)]
        budget_ms: u64,
    },
    BuildContext,
    EvaluateGate,
    CleanupStaleReviews,
    Reconcile,
    CheckRuntimeDeps {
        #[arg(long, value_name = "PATH", default_value = ".")]
        root: PathBuf,
    },
    Parity {
        #[arg(long, value_name = "DIR")]
        fixtures: PathBuf,
    },
}

#[derive(Clone, Debug, Subcommand)]
pub enum GateCommand {
    Apply,
}

impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Prepare => "prepare",
            Self::BudgetPlan { .. } => "budget-plan",
            Self::Gate { .. } => "gate",
            Self::Preflight { .. } => "preflight",
            Self::BuildContext => "build-context",
            Self::EvaluateGate => "evaluate-gate",
            Self::CleanupStaleReviews => "cleanup-stale-reviews",
            Self::Reconcile => "reconcile",
            Self::CheckRuntimeDeps { .. } => "check-runtime-deps",
            Self::Parity { .. } => "parity",
        }
    }
}
