//! `rytm-app` — application shell wiring `rytm-core`, `rytm-innertube`, `rytm-audio`,
//! `rytm-db`, `rytm-services`, `rytm-win`, and `rytm-server` into the `rytm`,
//! `UltraFastYT`, and `ryt` executables.

pub mod ai_agent;
pub mod assets;
pub mod backend;
pub mod cli;
pub mod desktop;
pub mod desktop_install;
pub mod mcp;
pub mod updater;

use std::ffi::OsString;
use std::io::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rytm_core::AppAxis;
use rytm_server::ServerState;
use rytm_win::ipc::{
    InstanceCommand, InstanceGuard, InstanceInfo, clear_instance_info, forward_command,
    is_process_alive, read_instance_info, write_instance_info,
};
use tokio::runtime::Builder as RuntimeBuilder;
use tokio::sync::Notify;
use tracing_subscriber::EnvFilter;

use crate::assets::static_assets_provider;
use crate::backend::{resolve_config_manager, resolve_data_dir, LiveBackend};
use crate::cli::CliArgs;
use crate::desktop::{build_app_router, DesktopSignal, DesktopSignalSender};
#[cfg(feature = "desktop")]
use crate::desktop::{run_desktop, DesktopConfig};

/// Raw argv tokens that always produce console output (help text, version
/// line, or the server URL) and therefore force the parent-console attach.
const CONSOLE_ATTACH_FLAGS: &[&str] = &[
    "--help",
    "-h",
    "--version",
    "-V",
    "--web",
    "--print-url",
    "--json",
];

/// Subcommand names; each one prints to the console before the process exits.
const CONSOLE_ATTACH_SUBCOMMANDS: &[&str] = &[
    "play",
    "pause",
    "next",
    "prev",
    "status",
    "search",
    "yt",
    "mcp",
    "ai",
    "playlist",
    "queue",
    "axis",
    "ui",
    "install",
    "uninstall",
    "update",
];

/// Returns `true` when the given argv (without argv[0]) will print CLI output:
/// any help/version flag, `--web`, `--print-url`, or a subcommand. Values that
/// belong to `--port` / `--axis` are skipped first, so `--axis yt` never
/// mistakes the value `yt` for the `yt` subcommand.
pub fn should_attach_parent_console(args: &[OsString]) -> bool {
    let mut expecting_value = false;
    for token in args {
        let token = token.to_string_lossy();
        if expecting_value {
            // The value of the previous `--port` / `--axis`; never a command.
            expecting_value = false;
            continue;
        }
        if matches!(token.as_ref(), "--port" | "--axis") {
            // `--port=8123` arrives as one token and skips this branch.
            expecting_value = true;
            continue;
        }
        if CONSOLE_ATTACH_FLAGS.contains(&token.as_ref())
            || CONSOLE_ATTACH_SUBCOMMANDS.contains(&token.as_ref())
        {
            return true;
        }
    }
    false
}

/// Attach to the parent's console only when this invocation will print CLI
/// output (see [`should_attach_parent_console`]). A plain GUI launch must not
/// bind to the launching terminal's console, or the GUI would answer that
/// terminal's Ctrl+C and die with it; when attaching is warranted, redirected
/// pipes (a valid stdout handle) are left untouched and console-less CLI
/// invocations attach cleanly to the parent terminal.
pub fn attach_parent_console_if_needed() {
    #[cfg(windows)]
    {
        let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
        if !should_attach_parent_console(&argv) {
            return;
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetStdHandle(n_std_handle: u32) -> isize;
            fn AttachConsole(dw_process_id: u32) -> i32;
        }
        const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        // 0 (NULL) and -1 (INVALID_HANDLE_VALUE) both mean "no stdout handle".
        let stdout = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if stdout == 0 || stdout == -1 {
            // Ignored: nothing to attach to (Explorer double-click) is fine.
            let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        }
    }
}

/// Entry point shared by the `rytm` and `ryt` binaries.
pub fn run_app(args: CliArgs, default_axis: AppAxis) -> Result<(), String> {
    init_tracing();

    let data_dir = resolve_data_dir(args.portable);
    if args.auth_window {
        #[cfg(feature = "desktop")]
        {
            let config = resolve_config_manager(args.portable, &data_dir).load_or_default();
            let locale = rytm_core::i18n::Locale::resolve(&config.locale);
            return desktop::run_auth_window_only(
                &data_dir,
                locale.code(),
                args.auth_switch_account,
            );
        }
        #[cfg(not(feature = "desktop"))]
        return Err("YouTube Music sign-in requires the desktop feature".into());
    }

    let runtime = RuntimeBuilder::new_multi_thread()
        .enable_all()
        .thread_name("rytm-tokio")
        .build()
        .map_err(|e| format!("failed to initialize Tokio runtime: {e}"))?;

    if let Some(command) = args.command {
        match command {
            cli::CliCommand::Mcp {
                url,
                token,
                no_ui_tools,
            } => {
                let client = mcp::McpBridgeClient::discover_or_lazy(Some(&data_dir), url, token);
                return runtime.block_on(mcp::run_stdio_server_with_options(
                    client,
                    mcp::McpServerOptions {
                        include_ui_tools: !no_ui_tools,
                    },
                ));
            }
            cli::CliCommand::Update {
                check,
                version,
                stable_only,
                no_relaunch,
                allow_dev,
                dry_run,
            } => {
                let target = updater::InstallTarget::current(allow_dev);
                let mut status = updater::initial_status(&target);
                let config = resolve_config_manager(args.portable, &data_dir).load_or_default();
                let result = runtime.block_on(async {
                    let update = updater::check_for_updates(
                        updater::API_BASE_URL,
                        &mut status,
                        !stable_only && config.update_include_prereleases,
                        version.as_deref(),
                    ).await?;
                    if let Some(update) = update
                        && !check && !dry_run
                    {
                        let target = target?;
                        target.ensure_allowed()?;
                        let staged = updater::stage_and_verify_update(&update, |_, message| {
                            if !args.json {
                                eprintln!("{message}");
                            }
                        }).await?;
                        quit_running_instance_for_update(&data_dir).await?;
                        updater::spawn_detached_updater(staged, &target, &update, updater::RelaunchOptions {
                            portable: args.portable,
                            no_relaunch,
                            web: args.web,
                        })?;
                        status.state = "restarting".into();
                        status.message = Some(if no_relaunch {
                            "Verified the update. Installation will finish after this process exits.".into()
                        } else {
                            "Verified the update. UltraFastYT will restart after installation.".into()
                        });
                    }
                    Ok::<_, String>(())
                });
                if let Err(error) = &result {
                    status.state = "error".into();
                    status.error = Some(error.clone());
                    status.message = None;
                }
                if args.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&status).map_err(|error| error.to_string())?
                    );
                } else if let Some(message) = status.message {
                    println!("{message}");
                    if status.available
                        && let Some(reason) = status.cannot_self_update_reason
                    {
                        println!("{reason}");
                    }
                }
                return result;
            }
            cli::CliCommand::Install {
                install_dir,
                in_place,
                no_desktop,
                no_startup,
                no_path,
                music_only,
                dry_run,
            } => {
                let report = desktop_install::install(&desktop_install::InstallOptions {
                    install_dir,
                    in_place,
                    no_desktop,
                    no_startup,
                    no_path,
                    music_only,
                    dry_run,
                })?;
                println!("{}", report.render(args.json)?);
                return Ok(());
            }
            cli::CliCommand::Uninstall {
                install_dir,
                keep_binaries,
                dry_run,
            } => {
                if !dry_run {
                    let instance_pid = read_instance_info(&data_dir)
                        .ok()
                        .flatten()
                        .map(|info| info.pid);
                    if runtime
                        .block_on(forward_command(&data_dir, &InstanceCommand::Quit))
                        .is_ok_and(|reply| reply.ok)
                    {
                        let deadline = Instant::now() + Duration::from_secs(2);
                        while instance_pid.is_some_and(is_process_alive)
                            && Instant::now() < deadline
                        {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
                let report = desktop_install::uninstall(&desktop_install::UninstallOptions {
                    install_dir,
                    keep_binaries,
                    dry_run,
                })?;
                println!("{}", report.render(args.json)?);
                return Ok(());
            }
            other => {
                let output = runtime.block_on(cli::execute_subcommand_with_format(
                    &data_dir,
                    &other,
                    args.json,
                ))?;
                println!("{output}");
                return Ok(());
            }
        }
    }

    // Single-instance guard: acquire atomic OS lock per data_dir first. When
    // another process holds the lock, retry forwarding `Show` up to 5 seconds
    // while waiting for the primary's IPC listener to initialize (or reclaim if
    // the exiting primary just released its lock). `--web` servers may run
    // alongside an existing desktop instance.
    let mut _instance_guard: Option<InstanceGuard> = None;
    if !args.web {
        let mut lock_contended = false;
        let mut guard = match InstanceGuard::claim(&data_dir) {
            Ok(Some(g)) => Some(g),
            Ok(None) => {
                lock_contended = true;
                None
            }
            Err(err) => {
                tracing::warn!(error = %err, "single-instance lock probe failed; falling back to IPC check");
                None
            }
        };

        if guard.is_none() && lock_contended {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match runtime.block_on(forward_command(&data_dir, &InstanceCommand::Show)) {
                    Ok(reply) if reply.ok => {
                        tracing::info!("forwarded show to existing instance");
                        return Ok(());
                    }
                    _ => {}
                }
                if let Ok(Some(reclaimed)) = InstanceGuard::claim(&data_dir) {
                    guard = Some(reclaimed);
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            if guard.is_none() {
                return Err(
                    "another UltraFastYT instance is already running for this data directory"
                        .to_string(),
                );
            }
        } else if guard.is_none() {
            match runtime.block_on(forward_command(&data_dir, &InstanceCommand::Show)) {
                Ok(reply) if reply.ok => {
                    tracing::info!("forwarded show to existing instance");
                    return Ok(());
                }
                _ => {}
            }
        }
        _instance_guard = guard;

        #[cfg(not(feature = "desktop"))]
        return Err(
            "native desktop window is disabled in this headless build (compiled without the `desktop` feature). Re-run with `--web` for the HTTP/WebSocket web UI, `mcp` for the MCP stdio server, or `--help` for CLI subcommands."
                .to_string(),
        );
    }

    // Both desktop and `--web` share `data_dir/auth_exports`: always enforce
    // private ACLs on startup and sweep only jars whose creating PID exited.
    let auth_exports = data_dir.join("auth_exports");
    if let Err(err) = rytm_win::dpapi::ensure_private_dir(&auth_exports) {
        tracing::warn!(error = %err, "failed to harden auth_exports directory");
    } else {
        let swept = rytm_win::dpapi::sweep_stale_pid_files(&auth_exports, "rytm-cookies-", ".txt");
        if swept > 0 {
            tracing::debug!(swept, "removed stale exported cookie jars on startup");
        }
    }

    let initial_axis = args.resolve_initial_axis(default_axis);
    let config_manager = resolve_config_manager(args.portable, &data_dir);
    let backend = LiveBackend::new_with_portable(
        config_manager,
        data_dir.clone(),
        initial_axis,
        args.web,
        args.portable,
    )?;

    let token = uuid::Uuid::new_v4().simple().to_string();
    let server_state = ServerState::new(Arc::new(backend.clone()), token)
        .with_static_assets(static_assets_provider())
        .with_allowed_upstream_url(backend.config_snapshot().invidious_url.as_deref());
    let server_state = Arc::new(server_state);
    backend.attach_server_state(&server_state);

    let ticker_handle = {
        let _guard = runtime.enter();
        backend.spawn_background_ticker()
    };

    if args.web {
        run_web_server(
            runtime,
            backend,
            server_state,
            ticker_handle,
            args,
            data_dir,
        )
    } else {
        #[cfg(feature = "desktop")]
        {
            let config = DesktopConfig {
                initial_axis,
                initial_mini: args.mini,
                port: args.port,
                no_tray: args.no_tray,
                print_url: args.print_url,
                data_dir,
            };
            if args.legacy_webview {
                run_desktop(
                    Arc::new(runtime),
                    backend,
                    server_state,
                    ticker_handle,
                    config,
                )
            } else {
                desktop::run_native_desktop(
                    runtime,
                    backend,
                    server_state,
                    ticker_handle,
                    config,
                    args.portable,
                )
            }
        }
        #[cfg(not(feature = "desktop"))]
        {
            unreachable!("non-web headless invocation returns before LiveBackend initialization")
        }
    }
}

async fn quit_running_instance_for_update(data_dir: &std::path::Path) -> Result<(), String> {
    let instance = read_instance_info(data_dir).map_err(|error| error.to_string())?;
    let Some(instance) = instance.filter(|info| info.pid != 0 && is_process_alive(info.pid)) else {
        return Ok(());
    };
    match forward_command(data_dir, &InstanceCommand::Quit).await {
        Ok(reply) if reply.ok => {}
        _ if !is_process_alive(instance.pid) => return Ok(()),
        Ok(reply) => return Err(format!("UltraFastYT could not quit: {}", reply.message)),
        Err(error) => return Err(format!("UltraFastYT could not quit: {error}")),
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while is_process_alive(instance.pid) {
        if Instant::now() >= deadline {
            return Err("UltraFastYT did not exit within 30 seconds.".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

fn run_web_server(
    runtime: tokio::runtime::Runtime,
    backend: LiveBackend,
    server_state: Arc<ServerState>,
    ticker_handle: tokio::task::JoinHandle<()>,
    args: CliArgs,
    data_dir: std::path::PathBuf,
) -> Result<(), String> {
    let result = runtime.block_on(async move {
        let shutdown = Arc::new(Notify::new());
        let signal_sender = web_shutdown_sender(&server_state, shutdown.clone());

        backend.attach_web_shutdown(signal_sender.clone());
        let router = build_app_router(server_state.clone(), backend.clone(), Some(signal_sender));
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, args.port))
            .await
            .map_err(|e| format!("failed to bind 127.0.0.1:{}: {e}", args.port))?;
        let bound_port = listener
            .local_addr()
            .map_err(|e| format!("failed to inspect local address: {e}"))?
            .port();
        backend.set_local_endpoint(
            format!("http://127.0.0.1:{bound_port}"),
            server_state.token.clone(),
        );

        let info = InstanceInfo {
            port: bound_port,
            token: server_state.token.clone(),
            pid: std::process::id(),
        };
        let other_live_instance = matches!(
            read_instance_info(&data_dir),
            Ok(Some(existing)) if existing.pid != 0 && existing.pid != info.pid && is_process_alive(existing.pid)
        );
        let owns_instance_file = if other_live_instance {
            false
        } else {
            if let Err(err) = write_instance_info(&data_dir, &info) {
                tracing::warn!(error = %err, "failed to write instance.json");
                false
            } else {
                true
            }
        };

        let url = format!(
            "http://127.0.0.1:{bound_port}/?token={}",
            server_state.token
        );
        println!("{url}");
        let _ = std::io::stdout().flush();

        let server_result = serve_web_until_shutdown(listener, router, server_state, shutdown).await;

        ticker_handle.abort();
        backend.shutdown_sidecars().await;
        stop_web_playback(move || backend.stop_playback(), Duration::from_secs(2)).await;
        if owns_instance_file {
            let _ = clear_instance_info(&data_dir);
        }

        server_result.map_err(|e| format!("web server error: {e}"))
    });
    // Tokio's normal runtime drop waits for running blocking tasks to finish.
    runtime.shutdown_background();
    result
}

async fn stop_web_playback(stop: impl FnOnce() + Send + 'static, timeout: Duration) {
    match tokio::time::timeout(timeout, tokio::task::spawn_blocking(stop)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(%error, "web audio shutdown task failed"),
        Err(_) => tracing::warn!("web audio shutdown timed out"),
    }
}

fn web_shutdown_sender(state: &Arc<ServerState>, shutdown_tx: Arc<Notify>) -> DesktopSignalSender {
    let state = Arc::downgrade(state);
    Arc::new(move |sig| {
        if matches!(sig, DesktopSignal::Quit) {
            if let Some(state) = state.upgrade() {
                state.trigger_shutdown();
            }
            shutdown_tx.notify_one();
        }
    })
}

async fn serve_web_until_shutdown(
    listener: tokio::net::TcpListener,
    router: axum::Router,
    state: Arc<ServerState>,
    shutdown: Arc<Notify>,
) -> std::io::Result<()> {
    let graceful = Arc::new(Notify::new());
    let graceful_wait = graceful.clone();
    let server = async move {
        axum::serve(listener, router.into_make_service())
            .with_graceful_shutdown(async move { graceful_wait.notified().await })
            .await
    };
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => return result,
        _ = wait_for_shutdown_signal(shutdown) => {}
    }
    state.trigger_shutdown();
    graceful.notify_one();
    match tokio::time::timeout(Duration::from_secs(3), server).await {
        Ok(result) => result,
        Err(_) => {
            tracing::warn!("web server graceful shutdown timed out");
            Ok(())
        }
    }
}

async fn wait_for_shutdown_signal(shutdown_wait: Arc<Notify>) {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {
                        tracing::info!("received Ctrl+C; shutting down rytm web server");
                    }
                    _ = sigterm.recv() => {
                        tracing::info!("received SIGTERM; shutting down rytm web server");
                    }
                    _ = shutdown_wait.notified() => {
                        tracing::info!("received IPC quit; shutting down rytm web server");
                    }
                }
                return;
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to install SIGTERM handler; falling back to Ctrl+C");
            }
        }
    }
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("received Ctrl+C; shutting down rytm web server");
        }
        _ = shutdown_wait.notified() => {
            tracing::info!("received IPC quit; shutting down rytm web server");
        }
    }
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

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::should_attach_parent_console;

    #[tokio::test]
    async fn web_playback_cleanup_returns_while_audio_driver_is_stalled() {
        use super::*;
        let (release, stalled) = std::sync::mpsc::channel();
        let (started, started_rx) = tokio::sync::oneshot::channel();
        let cleanup = tokio::spawn(stop_web_playback(
            move || {
                let _ = started.send(());
                let _ = stalled.recv();
            },
            Duration::from_millis(25),
        ));
        started_rx.await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), cleanup)
            .await
            .expect("cleanup waited for the stalled driver")
            .unwrap();
        release.send(()).unwrap();
    }

    #[tokio::test]
    async fn web_quit_closes_active_websocket_and_finishes_under_two_seconds() {
        use super::*;
        use rytm_server::{MockBackend, build_router};
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::{TcpListener, TcpStream};

        let cache_dir =
            std::env::temp_dir().join(format!("rytm-web-test-{}", uuid::Uuid::new_v4()));
        let state = Arc::new(ServerState::new(
            Arc::new(MockBackend::new(&cache_dir)),
            "ws-test",
        ));
        let shutdown = Arc::new(Notify::new());
        let quit = web_shutdown_sender(&state, shutdown.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(serve_web_until_shutdown(
            listener,
            build_router(state.clone()),
            state,
            shutdown,
        ));

        let mut socket = tokio::time::timeout(Duration::from_secs(2), async {
            let mut socket = TcpStream::connect(address).await.unwrap();
            let upgrade = format!(
                "GET /ws?token=ws-test HTTP/1.1\r\n\
                 Host: {address}\r\n\
                 Connection: Upgrade\r\n\
                 Upgrade: websocket\r\n\
                 Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
                 Sec-WebSocket-Version: 13\r\n\r\n"
            );
            socket.write_all(upgrade.as_bytes()).await.unwrap();
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            socket.read_line(&mut line).await.unwrap();
            assert!(line.starts_with("HTTP/1.1 101"), "{line}");
            loop {
                line.clear();
                assert_ne!(socket.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            assert_eq!(socket.read_u8().await.unwrap(), 0x81);
            let length = match socket.read_u8().await.unwrap() {
                126 => socket.read_u16().await.unwrap().into(),
                127 => socket.read_u64().await.unwrap() as usize,
                length => length.into(),
            };
            socket.read_exact(&mut vec![0; length]).await.unwrap();
            socket
        })
        .await
        .expect("WebSocket did not receive its initial state");

        tokio::time::timeout(Duration::from_secs(2), async {
            quit(DesktopSignal::Quit);
            assert_eq!(socket.read_u16().await.unwrap(), 0x8800);
            server.await.unwrap().unwrap();
        })
        .await
        .expect("WebSocket or web server failed to shut down within two seconds");
        let _ = std::fs::remove_dir_all(cache_dir);
    }

    fn argv(tokens: &[&str]) -> Vec<OsString> {
        tokens.iter().map(OsString::from).collect()
    }

    #[test]
    fn empty_args_do_not_attach_console() {
        assert!(!should_attach_parent_console(&[]));
    }

    #[test]
    fn gui_only_flags_do_not_attach_console() {
        assert!(!should_attach_parent_console(&argv(&[
            "--mini",
            "--portable"
        ])));
        assert!(!should_attach_parent_console(&argv(&[
            "--youtube",
            "--no-tray"
        ])));
    }

    #[test]
    fn option_values_are_not_subcommands() {
        assert!(!should_attach_parent_console(&argv(&[
            "--axis", "music", "--port", "0"
        ])));
        // Values that happen to equal a subcommand name are still values.
        assert!(!should_attach_parent_console(&argv(&["--axis", "yt"])));
        assert!(!should_attach_parent_console(&argv(&[
            "--port", "8123", "--mini"
        ])));
    }

    #[test]
    fn console_flags_attach_console() {
        for token in ["--help", "-h", "--version", "-V", "--json"] {
            assert!(
                should_attach_parent_console(&argv(&[token])),
                "{token} must attach the parent console"
            );
        }
        assert!(should_attach_parent_console(&argv(&[
            "--web",
            "--print-url"
        ])));
    }

    #[test]
    fn subcommands_attach_console() {
        assert!(should_attach_parent_console(&argv(&["play", "track"])));
        assert!(should_attach_parent_console(&argv(&["status"])));
        assert!(should_attach_parent_console(&argv(&[
            "--mini", "play", "Nujabes"
        ])));
        for subcmd in ["mcp", "ai", "playlist", "queue", "axis", "ui"] {
            assert!(
                should_attach_parent_console(&argv(&[subcmd])),
                "{subcmd} must attach the parent console"
            );
        }
    }
}
