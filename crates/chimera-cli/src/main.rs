//! Chimera 命令行入口。见 `docs/ARCHITECTURE.md` §7。

use clap::Parser;

#[derive(Parser)]
#[command(name = "chimera", version)]
struct Cli {}

fn main() {
    Cli::parse();
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::{Parser, error::ErrorKind};

    #[test]
    fn version_flag_displays_package_version() {
        let result = Cli::try_parse_from(["chimera", "--version"]);
        let Err(output) = result else {
            panic!("--version did not produce version output");
        };

        assert_eq!(output.kind(), ErrorKind::DisplayVersion);
        assert_eq!(
            output.to_string(),
            concat!("chimera ", env!("CARGO_PKG_VERSION"), "\n")
        );
    }
}
