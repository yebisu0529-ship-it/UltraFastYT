#![cfg_attr(all(windows, not(debug_assertions), feature = "desktop"), windows_subsystem = "windows")]

use clap::Parser;
use rytm_app::cli::CliArgs;
use rytm_core::AppAxis;

fn main() {
    rytm_app::attach_parent_console_if_needed();
    let args = CliArgs::parse();
    let opens_window = args.command.is_none() && !args.web;
    if let Err(err) = rytm_app::run_app(args, AppAxis::Music) {
        tracing::error!(error = %err, "UltraFastYT stops");
        eprintln!("UltraFastYT: {err}");
        if opens_window {
            rytm_app::applog::show_start_error(&err);
        }
        std::process::exit(1);
    }
}
