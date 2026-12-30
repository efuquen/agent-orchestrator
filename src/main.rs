use clap::Parser;

#[derive(Parser)]
#[command(
    about = "Generate agent-orchestrator contracts",
    arg_required_else_help = true
)]
struct Args {
    /// Write review and planner JSON schemas to ./schemas
    #[arg(long)]
    emit_schemas: bool,
}

fn main() -> std::io::Result<()> {
    run(Args::parse(), "schemas".as_ref())
}

fn run(args: Args, dir: &std::path::Path) -> std::io::Result<()> {
    if args.emit_schemas {
        agent_orchestrator::schemas::emit(dir)?;
    }
    Ok(())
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
            Args {
                emit_schemas: false,
            },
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
        std::fs::remove_dir_all(dir).unwrap();
    }
}
