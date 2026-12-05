use clap::Parser;
use rust_i18n::t;

rust_i18n::i18n!("../../locales", fallback = "en");

#[derive(Parser)]
#[command(name = "ksamods", version, about = t!("cli.about").to_string())]
struct Cli {}

fn main() {
    let _cli = Cli::parse();

    match ksamods_store::paths::logs_dir() {
        Ok(dir) => {
            if let Err(error) = ksamods_store::logging::init(&dir, "ksamods") {
                eprintln!(
                    "{}",
                    t!("error.logging", dir = dir.display(), error = error)
                );
            }
        }
        Err(error) => eprintln!("{}", t!("error.no_app_dir", error = error)),
    }
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "ksamods starting");
}
