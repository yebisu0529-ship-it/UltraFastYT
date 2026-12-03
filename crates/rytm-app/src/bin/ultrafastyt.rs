use clap::Parser;
use rytm_app::cli::CliArgs;
use rytm_core::AppAxis;

fn main() {
    let args = CliArgs::parse();
    if let Err(err) = rytm_app::run_app(args, AppAxis::Music) {
        eprintln!("UltraFastYT: {err}");
        std::process::exit(1);
    }
}
