use clap::Parser;
use rytm_app::cli::CliArgs;
use rytm_core::AppAxis;

fn main() {
    let args = CliArgs::parse();
    if let Err(err) = rytm_app::run_app(args, AppAxis::YouTube) {
        eprintln!("ryt: {err}");
        std::process::exit(1);
    }
}
