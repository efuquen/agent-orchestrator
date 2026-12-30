mod prompt;
mod simulation;

use clap::{ArgGroup, Parser};
use prompt::{Result, Role, Workflow};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    about = "Preview agent-orchestrator workflows offline",
    arg_required_else_help = true,
    group(ArgGroup::new("mode").required(true).args(["emit_schemas", "simulate", "print_prompt", "validate_output"]))
)]
struct Args {
    /// Write all three role schemas to ./schemas
    #[arg(long)]
    emit_schemas: bool,
    /// Rehearse a synthetic milestone with virtual time
    #[arg(long)]
    simulate: bool,
    /// Show a role's instructions for a sample task
    #[arg(long)]
    print_prompt: Option<Role>,
    /// Check one JSON response from stdin against a role contract
    #[arg(long, conflicts_with = "config")]
    validate_output: Option<Role>,
    /// Trusted local TOML profile (omit for built-in roles without plugins)
    #[arg(long, conflicts_with = "emit_schemas")]
    config: Option<PathBuf>,
}

fn run(args: Args, dir: &std::path::Path) -> Result<()> {
    if args.emit_schemas {
        return Ok(agent_orchestrator::schemas::emit(dir)?);
    }
    if let Some(role) = args.validate_output {
        role.validate(&std::io::read_to_string(std::io::stdin())?)?;
        println!("Valid {role:?} report");
        return Ok(());
    }
    let workflow = Workflow::load(args.config.as_deref())?;
    if let Some(role) = args.print_prompt {
        println!("{}", workflow.compose(role, role.example())?);
    } else {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()?;
        print!("{}", runtime.block_on(simulation::run(&workflow))?);
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run(Args::parse(), "schemas".as_ref()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_writes_require_explicit_opt_in() {
        let dir = std::env::temp_dir().join(format!("m1-cli-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let output = dir.join("schemas");
        run(
            Args::parse_from(["agent-orchestrator", "--simulate"]),
            &output,
        )
        .unwrap();
        assert!(!output.exists());
        run(
            Args::parse_from(["agent-orchestrator", "--emit-schemas"]),
            &output,
        )
        .unwrap();
        assert!(output.join("review.schema.json").is_file());
        assert!(output.join("planner.schema.json").is_file());
        assert!(output.join("implementer.schema.json").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
