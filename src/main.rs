use clap::Parser;

#[tokio::main]
async fn main() {
    let cli = lanslice::cli::Cli::parse();
    if let Err(err) = lanslice::app::run(cli).await {
        eprintln!("\n  error: {err:#}\n");
        std::process::exit(1);
    }
}
