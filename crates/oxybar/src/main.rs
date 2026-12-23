//! Entry point: parse arguments, then either run the bar or act as a client.
//! Only wiring lives here; this file is exempt from the coverage requirement.

use std::io::IsTerminal;
use std::process::ExitCode;

use oxybar_core::cli::{self, Cli};
use oxybar_core::{config, logging};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let name = config::bar_name(args.first().map(String::as_str));
    let env = |k: &str| std::env::var(k).ok();
    match cli::parse(args.get(1..).unwrap_or_default()) {
        Ok(Cli::Help) => println!("{}", cli::USAGE),
        Ok(Cli::Version) => println!("{name} {}", env!("CARGO_PKG_VERSION")),
        Ok(Cli::Client(request)) => {
            let socket = config::socket_path(&name, &env);
            let code = cli::run_client(&socket, &request, &mut std::io::stderr());
            return ExitCode::from(code as u8);
        }
        Ok(Cli::Daemon { config }) => {
            let ansi = std::io::stderr().is_terminal();
            let subscriber = logging::subscriber(env("RUST_LOG").as_deref(), ansi, std::io::stderr);
            tracing::subscriber::set_global_default(subscriber).expect("logging is set up once");
            let config = config::find_config(&name, config.as_deref(), &env);
            if let Err(e) = oxybar_macos::run(&name, config) {
                eprintln!("{name}: {e}");
                return ExitCode::FAILURE;
            }
        }
        Err(e) => {
            eprintln!("{name}: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
