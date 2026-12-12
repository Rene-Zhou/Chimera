//! 本地 CHM 查询与 stdio MCP 服务。

mod book;
mod commands;
mod mcp;

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use commands::{BookArgs, CiteArgs, Failure, ReadArgs, Report, ResolveArgs, SearchArgs};

#[derive(Parser)]
#[command(
    name = "chimera",
    version,
    about = "Query local CHM books and cite passages",
    after_help = "Exit codes: 0 success, 1 other error, 2 usage error, 3 cannot open book, 4 not found, 5 index error."
)]
struct Cli {
    /// Emit versioned JSON. For mcp, describe the server without starting it.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Identify a CHM and show its metadata.
    Info(BookArgs),
    /// List the table of contents and its search scope IDs.
    Toc(BookArgs),
    /// Find candidate pages in one book.
    Search(SearchArgs),
    /// Read and verify a passage from a page.
    Read(ReadArgs),
    /// Resolve an href or path using the book's link rules.
    Resolve(ResolveArgs),
    /// Create a locator and deep link for a passage verified with read.
    #[command(
        after_help = "Citation context has up to 32 characters on each side. The generated deep link has at most 40000 characters."
    )]
    Cite(CiteArgs),
    /// List books registered in the app's library.
    Library,
    /// Serve tools via MCP on stdin and stdout.
    Mcp,
}

fn run(cli: Cli) -> commands::Result<()> {
    let report = match cli.command {
        Command::Info(args) => commands::info(args),
        Command::Toc(args) => commands::toc(args),
        Command::Search(args) => commands::search(args),
        Command::Read(args) => commands::read(args),
        Command::Resolve(args) => commands::resolve(args),
        Command::Cite(args) => commands::cite(args),
        Command::Library => commands::library(),
        Command::Mcp if cli.json => Ok(mcp::metadata()),
        Command::Mcp => return mcp::run().map_err(Failure::Other),
    }?;
    write_report(report, cli.json).map_err(Failure::Other)
}

fn write_report(report: Report, json: bool) -> anyhow::Result<()> {
    let mut stdout = io::stdout().lock();
    if json {
        serde_json::to_writer(&mut stdout, &report.data)?;
        writeln!(stdout)?;
    } else {
        writeln!(stdout, "{}", terminal_text(&report.human))?;
    }
    Ok(())
}

fn terminal_text(text: &str) -> String {
    text.replace(
        |ch: char| ch.is_control() && !matches!(ch, '\n' | '\t'),
        "�",
    )
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(
                io::stderr().lock(),
                "chimera: {}",
                terminal_text(&error.to_string())
            );
            ExitCode::from(error.code())
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;

    use super::*;

    #[test]
    fn version_flag_displays_package_version() {
        let Err(output) = Cli::try_parse_from(["chimera", "--version"]) else {
            panic!("--version did not produce version output");
        };
        assert_eq!(output.kind(), ErrorKind::DisplayVersion);
        assert_eq!(
            output.to_string(),
            concat!("chimera ", env!("CARGO_PKG_VERSION"), "\n")
        );
    }
}
