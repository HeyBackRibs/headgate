use crate::budget::{plan_budget, BudgetError, BudgetInput};
use crate::cleanup_stale_reviews::{
    input_from_env as cleanup_input_from_env, run_cleanup, CleanupError,
};
use crate::cli::{Cli, Command, GateCommand};
use crate::evaluate_gate::{evaluate_gate, input_from_env as gate_input_from_env, GateError};
use crate::finding_registry::run_finding_registry;
use crate::github_output::{append_outputs, resolve_output_path};
use crate::parity::{run_parity, ParityError};
use crate::preflight::{run_preflight, PreflightError, PreflightOptions};
use crate::prior_context::{
    input_from_env as prior_context_input_from_env, run_prior_context,
    run_prior_context_fail_closed, PriorContextError,
};
use crate::reconcile::{
    input_from_env as reconcile_input_from_env, run_and_print as run_reconcile_and_print,
    ReconcileError,
};
use crate::repo_context::{
    input_from_env as repo_context_input_from_env, run_repo_context, RepoContextError,
};
use crate::runtime_deps::{check_runtime_dependencies, RuntimeDependencyError};
use crate::workflow::{run_gate_apply, run_prepare, WorkflowError};
use clap::Parser;
use std::fmt;
use std::io;
use std::path::PathBuf;

#[derive(Debug, Eq, PartialEq)]
pub struct CommandResult {
    pub command: &'static str,
    pub status: &'static str,
    pub message: &'static str,
}

impl CommandResult {
    pub fn outputs(&self) -> Vec<(String, String)> {
        vec![
            ("command".to_string(), self.command.to_string()),
            ("status".to_string(), self.status.to_string()),
            ("message".to_string(), self.message.to_string()),
        ]
    }
}

#[derive(Debug)]
pub enum HeadgatectlError {
    Cleanup(CleanupError),
    Budget(BudgetError),
    Gate(GateError),
    Output(io::Error),
    Parity(ParityError),
    Preflight(PreflightError),
    PriorContext(PriorContextError),
    Reconcile(ReconcileError),
    RepoContext(RepoContextError),
    RuntimeDeps(RuntimeDependencyError),
    RuntimeDepsViolation(usize),
    Workflow(WorkflowError),
}

impl fmt::Display for HeadgatectlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cleanup(err) => write!(formatter, "{err}"),
            Self::Budget(err) => write!(formatter, "{err}"),
            Self::Gate(err) => write!(formatter, "{err}"),
            Self::Output(err) => write!(formatter, "failed to write GitHub output: {err}"),
            Self::Parity(err) => write!(formatter, "{err}"),
            Self::Preflight(err) => write!(formatter, "{err}"),
            Self::PriorContext(err) => write!(formatter, "{err}"),
            Self::Reconcile(err) => write!(formatter, "{err}"),
            Self::RepoContext(err) => write!(formatter, "{err}"),
            Self::RuntimeDeps(err) => write!(formatter, "{err}"),
            Self::RuntimeDepsViolation(count) => {
                write!(
                    formatter,
                    "HeadGate runtime dependency guard failed with {count} violation(s)"
                )
            }
            Self::Workflow(err) => write!(formatter, "{err}"),
        }
    }
}

impl std::error::Error for HeadgatectlError {}

pub fn run() -> Result<(), HeadgatectlError> {
    let cli = Cli::parse();
    let print_completion = !matches!(
        cli.command,
        Command::Parity { .. }
            | Command::Prepare
            | Command::BudgetPlan { .. }
            | Command::Gate { .. }
            | Command::Preflight { .. }
            | Command::EvaluateGate
            | Command::CleanupStaleReviews
            | Command::BuildContext
            | Command::Reconcile
    );
    let result = run_command(cli.command, cli.github_output)?;

    if print_completion {
        println!(
            "headgatectl {} completed with status {}",
            result.command, result.status
        );
    }

    Ok(())
}

pub fn run_command(
    command: Command,
    github_output: Option<PathBuf>,
) -> Result<CommandResult, HeadgatectlError> {
    match command {
        Command::Prepare => {
            run_prepare(github_output).map_err(HeadgatectlError::Workflow)?;

            Ok(CommandResult {
                command: "prepare",
                status: "completed",
                message: "review context prepared",
            })
        }
        Command::BudgetPlan {
            mode,
            risk_tier,
            review_files,
            skipped_files,
            security_files,
            diff_lines,
            has_go,
            has_frontend,
            resolved_features,
            min_complexity,
            provider,
            model_override,
        } => {
            let plan = plan_budget(BudgetInput {
                mode,
                risk_tier,
                review_files,
                skipped_files,
                security_files,
                diff_lines,
                has_go,
                has_frontend,
                resolved_features,
                min_complexity,
                provider,
                model_override,
            })
            .map_err(HeadgatectlError::Budget)?;
            println!("{}", plan.to_json().map_err(HeadgatectlError::Budget)?);

            if let Some(path) = resolve_output_path(github_output) {
                append_outputs(path, &plan.outputs()).map_err(HeadgatectlError::Output)?;
            }

            Ok(CommandResult {
                command: "budget-plan",
                status: "completed",
                message: "review budget planned",
            })
        }
        Command::Gate {
            command: GateCommand::Apply,
        } => {
            run_gate_apply(github_output).map_err(HeadgatectlError::Workflow)?;

            Ok(CommandResult {
                command: "gate apply",
                status: "completed",
                message: "gate applied",
            })
        }
        Command::Preflight {
            paths,
            paths_file,
            budget_ms,
        } => {
            let report = run_preflight(PreflightOptions {
                paths,
                paths_file,
                budget_ms,
            })
            .map_err(HeadgatectlError::Preflight)?;
            println!("{}", report.to_json().map_err(HeadgatectlError::Preflight)?);

            Ok(CommandResult {
                command: "preflight",
                status: report.status,
                message: "deterministic preflight completed",
            })
        }
        Command::Parity { fixtures } => {
            let result = run_parity(&fixtures).map_err(HeadgatectlError::Parity)?;
            println!("{}", result.to_json().map_err(HeadgatectlError::Parity)?);

            Ok(CommandResult {
                command: "parity",
                status: "passed",
                message: "golden fixtures matched headgatectl parity contract",
            })
        }
        Command::EvaluateGate => {
            let decision = evaluate_gate(&gate_input_from_env().map_err(HeadgatectlError::Gate)?);
            if let Some(warning) = &decision.warning {
                println!("::warning::HeadGate gate: {warning}");
            }
            println!(
                "::notice::HeadGate gate decision: reason={} state={} headgate={} blockers={}",
                decision.reason, decision.state, decision.headgate_state, decision.active_blockers
            );
            if let Some(path) = resolve_output_path(github_output) {
                append_outputs(path, &decision.outputs()).map_err(HeadgatectlError::Output)?;
            } else {
                for (key, value) in decision.outputs() {
                    println!("{key}={value}");
                }
            }

            Ok(CommandResult {
                command: "evaluate-gate",
                status: "completed",
                message: "gate evaluated",
            })
        }
        Command::CleanupStaleReviews => {
            let input = cleanup_input_from_env().map_err(HeadgatectlError::Cleanup)?;
            let result = run_cleanup(&input).map_err(HeadgatectlError::Cleanup)?;
            println!(
                "::notice::Dismissed stale github-actions reviews: {}",
                join_ids(&result.dismissed)
            );

            Ok(CommandResult {
                command: "cleanup-stale-reviews",
                status: "completed",
                message: "stale reviews cleaned",
            })
        }
        Command::BuildContext => {
            let input = prior_context_input_from_env().map_err(HeadgatectlError::PriorContext)?;
            match run_prior_context(&input) {
                Ok(_) => {}
                Err(err) => {
                    let message = match &err {
                        PriorContextError::GhFailed(_) => "failed to fetch prior HeadGate context",
                        PriorContextError::Gh(_) => "failed to fetch prior HeadGate context",
                        PriorContextError::Json(_) => "failed to parse prior HeadGate context",
                        _ => return Err(HeadgatectlError::PriorContext(err)),
                    };
                    run_prior_context_fail_closed(&input, message)
                        .map_err(HeadgatectlError::PriorContext)?;
                    println!("::warning::HeadGate prior context: {message}");
                }
            }
            // Finding registry (slice 2): pure enrichment with an independent status — its
            // failure (including a panic: catch_unwind) never aborts build-context and never
            // touches prior_review_context.reconciliation_failed semantics.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_finding_registry(&input)
            })) {
                Ok(report) => {
                    println!(
                        "::notice::HeadGate finding registry: status={} entries={} unreadable={}",
                        report.status, report.entries, report.unreadable
                    );
                }
                Err(_) => {
                    // A panic must still leave a visible failed section AND a failed snapshot:
                    // without the snapshot the guard backstop silently disappears (fail-open if
                    // hostile data both panicked the registry and hid open blockers).
                    crate::finding_registry::write_failed_registry(
                        &input,
                        "registry panicked on malformed input",
                    );
                    println!("::warning::HeadGate finding registry: panicked; recorded failed status and continuing");
                }
            }

            let repo_context =
                repo_context_input_from_env().map_err(HeadgatectlError::RepoContext)?;
            let report = run_repo_context(&repo_context).map_err(HeadgatectlError::RepoContext)?;
            println!(
                "::notice::HeadGate repo context: status={} cache_hit={} tokens={}",
                report.status, report.cache_hit, report.estimated_tokens
            );

            Ok(CommandResult {
                command: "build-context",
                status: "completed",
                message: "prior context built",
            })
        }
        Command::Reconcile => {
            let input = reconcile_input_from_env().map_err(HeadgatectlError::Reconcile)?;
            run_reconcile_and_print(&input).map_err(HeadgatectlError::Reconcile)?;

            Ok(CommandResult {
                command: "reconcile",
                status: "completed",
                message: "review threads reconciled",
            })
        }
        Command::CheckRuntimeDeps { root } => {
            let report =
                check_runtime_dependencies(&root).map_err(HeadgatectlError::RuntimeDeps)?;
            for violation in &report.violations {
                eprintln!(
                    "{}:{}: {}",
                    violation.file, violation.line, violation.message
                );
                eprintln!("{}", violation.matched);
            }

            if let Some(path) = resolve_output_path(github_output) {
                let mut outputs = CommandResult {
                    command: "check-runtime-deps",
                    status: report.status,
                    message: if report.passed() {
                        "HeadGate runtime dependency guard passed"
                    } else {
                        "Forbidden HeadGate runtime dependency references found"
                    },
                }
                .outputs();
                outputs.extend(report.outputs());
                append_outputs(path, &outputs).map_err(HeadgatectlError::Output)?;
            }

            if !report.passed() {
                return Err(HeadgatectlError::RuntimeDepsViolation(
                    report.violations.len(),
                ));
            }

            println!("HeadGate runtime dependency guard passed.");
            Ok(CommandResult {
                command: "check-runtime-deps",
                status: "passed",
                message: "HeadGate runtime dependency guard passed",
            })
        }
    }
}

fn join_ids(ids: &[u64]) -> String {
    if ids.is_empty() {
        "none".to_string()
    } else {
        ids.iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_result_contains_github_actions_outputs() {
        let result = CommandResult {
            command: "prepare",
            status: "completed",
            message: "review context prepared",
        };

        assert_eq!(
            result.outputs(),
            vec![
                ("command".to_string(), "prepare".to_string()),
                ("status".to_string(), "completed".to_string()),
                ("message".to_string(), "review context prepared".to_string()),
            ]
        );
    }
}
