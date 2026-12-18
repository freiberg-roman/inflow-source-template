// `inflow-check <address>`: the test a source is written against. Exits 0 only when the hub could pull the
// channel, 4 when it answers but not as a channel must, 1 when it does not answer, 2 when it was misused.

use clap::Parser;
use inflow_check::Trouble;
use std::process::ExitCode;

/// Asks a channel's address as the hub would and says whether what answers is a channel.
#[derive(Parser)]
#[command(name = "inflow-check", version)]
struct Cli {
    /// The channel's address, with its parameters
    url: String,
    /// The bearer token, if the source asks for one
    #[arg(long, env = "INFLOW_SOURCE_TOKEN")]
    token: Option<String>,
    /// Print the findings as JSON
    #[arg(long)]
    json: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match inflow_check::run(&cli.url, cli.token.as_deref()) {
        Ok(report) => {
            if cli.json {
                println!("{}", report.json);
            } else {
                println!("{}", report.text);
            }
            ExitCode::from(if report.ok { 0 } else { 4 })
        }
        Err(trouble) => {
            eprintln!("{}", trouble.message());
            ExitCode::from(match trouble {
                Trouble::Network(_) => 1,
                Trouble::Usage(_) => 2,
            })
        }
    }
}
