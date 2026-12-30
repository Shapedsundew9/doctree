//! Entry point for the `doctree-mcp` stdio JSON-RPC server.
//!
//! All logging is strictly directed to `stderr` so `stdout` carries pure JSON-RPC frames.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use doctree_core::ENV_ROOT;
use doctree_mcp::DoctreeMcpServer;
use rmcp::ServiceExt;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "doctree-mcp",
    version,
    about = "Read/write-asymmetric MCP server for doctree specification workspaces"
)]
struct Cli {
    /// Absolute path to the doctree workspace root (falls back to `DOCTREE_ROOT`).
    #[arg(long)]
    root: Option<PathBuf>,

    /// Enforce read-only mode even if doctree.toml allows write tools.
    #[arg(long)]
    read_only: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    init_stderr_tracing();

    let cli = Cli::parse();
    let root = match resolve_root(cli.root) {
        Ok(path) => path,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::FAILURE;
        }
    };

    let server = match DoctreeMcpServer::new(&root, cli.read_only) {
        Ok(srv) => srv,
        Err(err) => {
            eprintln!("error: failed to initialize doctree-mcp: {err}");
            return ExitCode::FAILURE;
        }
    };

    tracing::info!(
        root = %server.root().display(),
        read_only = server.read_only(),
        tools = server.list_tool_names().len(),
        "Starting doctree-mcp over stdio"
    );

    let running = match server.serve(rmcp::transport::stdio()).await {
        Ok(service) => service,
        Err(err) => {
            eprintln!("error: MCP server initialization failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = running.waiting().await {
        eprintln!("error: MCP server task failed: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

fn init_stderr_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();
}

fn resolve_root(cli_root: Option<PathBuf>) -> Result<PathBuf, String> {
    let path = if let Some(p) = cli_root {
        p
    } else {
        let env_val = std::env::var(ENV_ROOT).map_err(|_| {
            format!("missing required workspace root: pass --root <abs-path> or set {ENV_ROOT}")
        })?;
        if env_val.trim().is_empty() {
            return Err(format!(
                "environment variable {ENV_ROOT} is empty; pass --root <abs-path>"
            ));
        }
        PathBuf::from(env_val)
    };

    if !path.is_absolute() {
        return Err(format!(
            "workspace root '{}' must be an absolute path (relative paths are rejected to prevent ambient cwd misrouting)",
            path.display()
        ));
    }

    Ok(path)
}
