use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use pidges::error::PidgesError;
use pidges::mcp;
use pidges::store::Store;

#[derive(Debug, Parser)]
#[command(
    name = "pidges",
    version,
    about = "Local file-backed MCP message and knowledge server for agents",
    long_about = "Serve the Model Context Protocol over stdio, backed by Markdown files in a local directory. \
                  Launch this command from an MCP client configuration."
)]
struct Cli {
    /// Directory for the message and knowledge store
    #[arg(long, env = "PIDGES_STORE", value_name = "DIR")]
    store: Option<PathBuf>,

    /// Disable local Git history for the knowledge base
    #[arg(
        long,
        env = "PIDGES_NO_GIT",
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        value_parser = parse_boolish
    )]
    no_git: bool,

    /// Print the resolved storage directory and exit
    #[arg(long)]
    print_store: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let store_path = match cli.store {
        Some(path) => expand_tilde(path),
        None => match default_store() {
            Ok(path) => path,
            Err(error) => {
                eprintln!("pidges: {error}");
                return ExitCode::FAILURE;
            }
        },
    };

    if cli.print_store {
        let resolved = dunce::canonicalize(&store_path)
            .or_else(|_| std::path::absolute(&store_path))
            .unwrap_or(store_path);
        println!("{}", resolved.display());
        return ExitCode::SUCCESS;
    }

    match run(&store_path, !cli.no_git) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pidges: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &std::path::Path, git_enabled: bool) -> Result<(), PidgesError> {
    let store = Store::open(path, git_enabled)?;
    eprintln!(
        "pidges {}: serving MCP over stdio, store: {} (kb Git history: {})",
        env!("CARGO_PKG_VERSION"),
        store.root().display(),
        if git_enabled { "enabled" } else { "disabled" }
    );
    mcp::serve(store)
}

fn default_store() -> Result<PathBuf, PidgesError> {
    dirs::data_local_dir()
        .map(|directory| directory.join("pidges"))
        .ok_or_else(|| {
            PidgesError::invalid_argument(
                "cannot determine the local data directory; use --store or PIDGES_STORE",
            )
        })
}

fn parse_boolish(value: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "" | "0" | "false" | "no" | "off" => Ok(false),
        "1" | "true" | "yes" | "on" => Ok(true),
        _ => Err(format!(
            "expected one of 1, true, yes, on, 0, false, no, off; got {value:?}"
        )),
    }
}

fn expand_tilde(path: PathBuf) -> PathBuf {
    let mut components = path.components();
    if matches!(components.next(), Some(std::path::Component::Normal(value)) if value == "~") {
        let rest: PathBuf = components.collect();
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    path
}
