//! `rytm-app` — application shell wiring `rytm-core`, `rytm-innertube`, `rytm-audio`,
//! `rytm-db`, `rytm-services`, `rytm-win`, and `rytm-server` into both the `rytm`
//! (RustYouTubeMusic) and `ryt` (RustYoutube) executables.

pub mod assets;
pub mod backend;
pub mod cli;
pub mod desktop;

use std::io::Write as _;
use std::sync::Arc;

use rytm_core::AppAxis;
use rytm_server::ServerState;
use rytm_win::ipc::{clear_instance_info, write_instance_info, InstanceInfo};
use tokio::runtime::Builder as RuntimeBuilder;
use tokio::sync::Notify;
use tracing_subscriber::EnvFilter;

use crate::assets::static_assets_provider;
use crate::backend::{resolve_config_manager, resolve_data_dir, LiveBackend};
use crate::cli::CliArgs;
use crate::desktop::{build_app_router, run_desktop, DesktopConfig, DesktopSignal, DesktopSignalSender};

/// Entry point shared by the `rytm` and `ryt` binaries.
pub fn run_app(args: CliArgs, default_axis: AppAxis) -> Result<(), String> {
    init_tracing();

    let data_dir = resolve_data_dir(args.portable);
    let runtime = Arc::new(
        RuntimeBuilder::new_multi_thread()
            .enable_all()
            .thread_name("rytm-tokio")
            .build()
            .map_err(|e| format!("failed to initialize Tokio runtime: {e}"))?,
    );

    if let Some(command) = args.command {
        let output = runtime.block_on(cli::execute_subcommand(&data_dir, &command))?;
        println!("{output}");
        return Ok(());
    }

    let initial_axis = args.resolve_initial_axis(default_axis);
    let config_manager = resolve_config_manager(args.portable, &data_dir);
    let backend = LiveBackend::new(config_manager, data_dir.clone(), initial_axis, args.web)?;

    let token = uuid::Uuid::new_v4().simple().to_string();
    let server_state = Arc::new(
        ServerState::new(Arc::new(backend.clone()), token.clone())
            .with_static_assets(static_assets_provider()),
    );
    backend.attach_server_state(&server_state);

    let ticker_handle = {
        let _guard = runtime.enter();
        backend.spawn_background_ticker()
    };

    if args.web {
        run_web_server(runtime, backend, server_state, ticker_handle, args, data_dir)
    } else {
        run_desktop(
            runtime,
            backend,
            server_state,
            ticker_handle,
            DesktopConfig {
                initial_axis,
                initial_mini: args.mini,
                port: args.port,
                no_tray: args.no_tray,
                print_url: args.print_url,
                data_dir,
            },
        )
    }
}

fn run_web_server(
    runtime: Arc<tokio::runtime::Runtime>,
    backend: LiveBackend,
    server_state: Arc<ServerState>,
    ticker_handle: tokio::task::JoinHandle<()>,
    args: CliArgs,
    data_dir: std::path::PathBuf,
) -> Result<(), String> {
    runtime.block_on(async move {
        let shutdown = Arc::new(Notify::new());
        let shutdown_tx = shutdown.clone();
        let signal_sender: DesktopSignalSender = Arc::new(move |sig| {
            if matches!(sig, DesktopSignal::Quit) {
                shutdown_tx.notify_waiters();
            }
        });

        let router = build_app_router(server_state.clone(), backend.clone(), Some(signal_sender));
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, args.port))
            .await
            .map_err(|e| format!("failed to bind 127.0.0.1:{}: {e}", args.port))?;
        let bound_port = listener
            .local_addr()
            .map_err(|e| format!("failed to inspect local address: {e}"))?
            .port();

        let info = InstanceInfo {
            port: bound_port,
            token: server_state.token.clone(),
            pid: std::process::id(),
        };
        if let Err(err) = write_instance_info(&data_dir, &info) {
            tracing::warn!(error = %err, "failed to write instance.json");
        }

        let url = format!("http://127.0.0.1:{bound_port}/?token={}", server_state.token);
        println!("{url}");
        let _ = std::io::stdout().flush();

        let shutdown_wait = shutdown.clone();
        let server_result = axum::serve(listener, router.into_make_service())
            .with_graceful_shutdown(async move {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {
                        tracing::info!("received Ctrl+C; shutting down rytm web server");
                    }
                    _ = shutdown_wait.notified() => {
                        tracing::info!("received IPC quit; shutting down rytm web server");
                    }
                }
            })
            .await;

        backend.stop_playback();
        ticker_handle.abort();
        let _ = clear_instance_info(&data_dir);

        server_result.map_err(|e| format!("web server error: {e}"))
    })
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,wry=warn,tao=warn,hyper=warn"));
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}
