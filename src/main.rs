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
    Args::parse();
    agent_orchestrator::schemas::emit("schemas".as_ref())
}
