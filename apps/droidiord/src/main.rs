//! DroiDiorD: mirror, control and manage Android devices (scrcpy + adb) from a
//! native GPUI window.
//!
//! Before GPUI starts, the executable may run in a headless or helper mode instead:
//!   * `--apply-update …`: put a staged update in place (see `droidiord_update::apply`).
//!   * `--install`: copy this build into the per-user install folder and start it there.
//!   * `--uninstall`: remove the per-user install (Settings › Apps runs this).
//!   * `--updated`: launch flag passed by the updater helper after swapping in a new build.
//!   * `--doctor`: run environment and device health checks and print the report.
//!   * `--mcp [--readonly]`: serve the local JSON-RPC 2.0 MCP server over stdio.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod build_info;
mod phone_window;
mod theme;
mod tray;
mod ui;
mod updates;

use droidiord_core::store::Store;
use droidiord_core::{Core, paths, portable};
use droidiord_update::{apply, install};
use gpui_kit::{AppContext as _, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if let Some(plan) = apply::ApplyPlan::from_args(&args) {
        return match plan {
            Ok(plan) => {
                let outcome = apply::run(&plan);
                if outcome.ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("--uninstall") {
        let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf()));
        return match dir.map(|d| install::uninstall(&d)) {
            Some(Ok(())) => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        };
    }
    if args.iter().any(|a| a == "--mcp") {
        portable::init();
        let readonly = args.iter().any(|a| a == "--readonly");
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            eprintln!("could not start async runtime for MCP server");
            return ExitCode::FAILURE;
        };
        return match rt.block_on(droidiord_core::mcp::serve_stdio(droidiord_core::mcp::McpConfig { readonly })) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("MCP server error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("--doctor") {
        portable::init();
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            eprintln!("could not start async runtime for diagnostics");
            return ExitCode::FAILURE;
        };
        let checks = rt.block_on(async {
            let devices = droidiord_core::adb::list_devices().await.unwrap_or_default();
            droidiord_core::system::run_doctor(&devices).await
        });
        print!("{}", droidiord_core::system::format_doctor_report(&checks));
        let failed = checks.iter().any(|c| c.level == droidiord_core::system::DoctorLevel::Fail);
        return if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }
    if args.first().map(String::as_str) == Some("--install") {
        let facts = build_info::facts();
        let result = std::env::current_exe()
            .map_err(droidiord_update::Error::from)
            .and_then(|exe| install::install_from(&exe, &install::default_install_dir(), &facts));
        return match result {
            Ok(installed) => {
                let _ = droidiord_update::platform::spawn_detached(&installed, &[]);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("install failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    let just_updated = args.iter().any(|a| a == "--updated");
    portable::init();
    droidiord_core::panic_log::install();
    let log_file = droidiord_core::init_logging();
    tracing::info!(
        build = %build_info::describe(&build_info::facts()),
        data = %paths::data_dir().display(),
        log = ?log_file,
        "{} starts",
        brand::NAME
    );

    let (core, events) = match Core::new() {
        Ok(pair) => pair,
        Err(e) => {
            tracing::error!("cannot start the backend: {e}");
            return ExitCode::FAILURE;
        }
    };
    core.start_device_tracker();

    let (store, store_error) = match Store::open_default() {
        Ok(store) => (store, None),
        Err(e) => {
            tracing::error!(%e, "database unavailable; settings will not be saved this session");
            (Store::open_in_memory().expect("an in-memory database always opens"), Some(e.to_string()))
        }
    };
    let store = Arc::new(store);
    let theme_id: String = store.setting_or("theme", "amoled".to_string());

    let quit_core = core.clone();
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        theme::apply(&theme_id, cx);
        app::bind_keys(cx);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1380.0), px(880.0)), cx))),
            titlebar: Some(TitlebarOptions { title: Some(brand::NAME.into()), ..Default::default() }),
            ..Default::default()
        };
        let open = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| app::DroidApp::new(core, events, store, store_error, just_updated, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(e) = open.await {
                tracing::error!(%e, "the main window did not open");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });

    quit_core.shutdown();
    tracing::info!("{} quits", brand::NAME);
    ExitCode::SUCCESS
}
