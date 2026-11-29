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
    about = "Local shared memory vault MCP server for agents",
    long_about = "Serve the Model Context Protocol over stdio, backed by a Git-versioned Markdown \
                  memory vault in a local directory. Launch this command from an MCP client \
                  configuration."
)]
struct Cli {
    /// Directory for the memory vault store
    #[arg(long, env = "PIDGES_STORE", value_name = "DIR")]
    store: Option<PathBuf>,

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

    match run(&store_path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pidges: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &std::path::Path) -> Result<(), PidgesError> {
    let store = Store::open(path)?;
    eprintln!(
        "pidges {}: serving MCP over stdio, store: {}",
        env!("CARGO_PKG_VERSION"),
        store.root().display()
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
