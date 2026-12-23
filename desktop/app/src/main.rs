//! The desktop window. Everything it does goes through `mdlib_engine::api`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use mdlib_engine::api::Api;
use mdlib_engine::config::Home;
use mdlib_engine::run::{self, RunOptions};
use mdlib_engine::{schedule, watch};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

type Shared<'a> = State<'a, Arc<Api>>;
const HIDDEN: &str = "--hidden";

/// Work that may take a while stays off the window's own thread.
async fn away<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn api(api: Shared<'_>, cmd: String, args: Value) -> Result<Value, String> {
    let api = api.inner().clone();
    away(move || api.call(&cmd, &args)).await
}

#[tauri::command]
async fn pick_folders(app: AppHandle) -> Result<Vec<PathBuf>, String> {
    away(move || {
        let picked = app.dialog().file().blocking_pick_folders().unwrap_or_default();
        Ok(picked.into_iter().filter_map(|p| p.into_path().ok()).collect())
    })
    .await
}

#[tauri::command]
async fn pick_file(app: AppHandle) -> Result<Option<PathBuf>, String> {
    away(move || Ok(app.dialog().file().blocking_pick_file().and_then(|p| p.into_path().ok()))).await
}

/// Open a folder or document that belongs to one of the jobs.
#[tauri::command]
async fn open_place(app: AppHandle, api: Shared<'_>, args: Value) -> Result<(), String> {
    let api = api.inner().clone();
    away(move || {
        let path = api.call("place", &args)?;
        app.opener().open_path(path.as_str().unwrap_or_default(), None::<&str>)?;
        Ok(())
    })
    .await
}

/// Open a web link from a document in the usual browser.
#[tauri::command]
fn open_link(app: AppHandle, url: String) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("Only web links can be opened.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Read the setting, or change it when `on` is given.
#[tauri::command]
fn start_with_windows(app: AppHandle, on: Option<bool>) -> Result<bool, String> {
    let auto = app.autolaunch();
    match on {
        Some(true) => auto.enable().map_err(|e| e.to_string())?,
        Some(false) => auto.disable().map_err(|e| e.to_string())?,
        None => {}
    }
    auto.is_enabled().map_err(|e| e.to_string())
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }
    let data = app.state::<Arc<Api>>().home.0.join("window");
    let made = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .data_directory(data)
        .title("Markdown Library")
        .inner_size(1180.0, 820.0)
        .min_inner_size(560.0, 480.0)
        .build();
    if let Err(e) = made {
        app.dialog().message(format!("The window could not be opened: {e}")).kind(MessageDialogKind::Error).show(|_| {});
    }
}

/// A scheduled run, started by Windows. Nothing is shown.
fn run_quietly(id: &str) -> i32 {
    let result = Home::default_location().and_then(|home| {
        home.job(id)?;
        run::run(&home, id, &RunOptions { trigger: "schedule".into(), ..Default::default() })
    });
    match result {
        Ok(Some(r)) if r.state != "done" => 1,
        Ok(_) => 0,
        Err(_) => 1,
    }
}

/// Put back schedules that have gone, such as after a newer version is installed.
fn restore_schedules(home: &Home) {
    let home = home.clone();
    std::thread::spawn(move || {
        let program = std::env::current_exe().unwrap_or_default().to_string_lossy().to_string();
        for job in home.jobs().into_iter().flatten() {
            if job.schedule.mode != "off" && !schedule::exists(&job.id) {
                let _ = schedule::apply(&job, &program);
            }
        }
    });
}

/// Used by the uninstaller, so that no scheduled run is left behind.
fn remove_schedules() -> i32 {
    if let Ok(home) = Home::default_location() {
        for job in home.jobs().into_iter().flatten() {
            let _ = schedule::remove(&job.id);
        }
    }
    0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--run-job", id] => std::process::exit(run_quietly(id)),
        ["--remove-schedules"] => std::process::exit(remove_schedules()),
        _ => {}
    }
    let hidden = args.iter().any(|a| a == HIDDEN);

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![HIDDEN])))
        .invoke_handler(tauri::generate_handler![api, pick_folders, pick_file, open_place, open_link, start_with_windows])
        .setup(move |app| {
            let home = Home::default_location()?;
            restore_schedules(&home);
            let watching = Some(watch::start(home.clone()));
            let app_program = std::env::current_exe()?.to_string_lossy().to_string();
            app.manage(Arc::new(Api { home, app_program, watching }));

            let open = MenuItem::with_id(app, "open", "Open Markdown Library", true, None::<&str>)?;
            let all = MenuItem::with_id(app, "run", "Run all jobs now", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().cloned().ok_or("no icon")?)
                .tooltip("Markdown Library")
                .menu(&Menu::with_items(app, &[&open, &all, &quit])?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show(app),
                    "run" => {
                        let api = app.state::<Arc<Api>>().inner().clone();
                        for job in api.home.jobs().into_iter().flatten() {
                            let _ = api.call("run", &json!({ "id": job.id }));
                        }
                    }
                    _ => app.exit(0),
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show(tray.app_handle());
                    }
                })
                .build(app)?;
            if !hidden {
                show(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing leaves the app in the notification area only when it has
            // something to do there.
            if let WindowEvent::CloseRequested { api: close, .. } = event {
                let home = window.state::<Arc<Api>>().home.clone();
                let needed = home.jobs().into_iter().flatten().any(|j| j.schedule.watch || run::is_running(&home, &j.id));
                if needed {
                    close.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("the app could not start")
        .run(move |_, event| {
            if let RunEvent::ExitRequested { api, code: None, .. } = event
                // An app started in the notification area stays there when its window closes.
                && hidden
            {
                api.prevent_exit();
            }
        });
}
