#[macro_use]
mod logger;
mod app_state;
mod asr;
mod commands;
mod config;
mod errors;
mod feedback;
mod hotkey;
mod hotword;
mod lang;
mod llm;
mod migration;
mod model;
mod model_test;
mod overlay;
mod paste;
mod permissions;
mod platform;
mod recording;
mod sound;
mod stats;
#[cfg(test)]
mod tests;
mod updater;

use app_state::*;
use tauri::{image::Image, tray::TrayIconBuilder, App, Listener, Manager, RunEvent};

/// The identifier of the installed release.
const RELEASE_IDENTIFIER: &str = "com.yolanda.voicepaste";
/// The identifier `pnpm dev` runs under (`src-tauri/tauri.dev.conf.json`).
const DEV_IDENTIFIER: &str = "com.yolanda.voicepaste.dev";

/// Whether a build may start under `identifier`, and if so whether it is the
/// installed release: the only build that imports an Electron installation and
/// installs updates. A debug build must never open the data of an installed
/// release, so it starts only under the development identifier.
fn startup(debug: bool, identifier: &str) -> Option<bool> {
    if debug {
        (identifier == DEV_IDENTIFIER).then_some(false)
    } else {
        Some(identifier == RELEASE_IDENTIFIER)
    }
}

pub(crate) fn is_production(identifier: &str) -> bool {
    startup(cfg!(debug_assertions), identifier) == Some(true)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    let identifier = context.config().identifier.clone();
    // Checked before anything resolves a path.
    let Some(production) = startup(cfg!(debug_assertions), &identifier) else {
        // No logger exists yet: it would need the data directory this refuses.
        eprintln!(
            "Debug builds run only as {DEV_IDENTIFIER}; start the app with `pnpm dev`. \
             This build is {identifier}."
        );
        std::process::exit(1);
    };
    let builder = tauri::Builder::default();

    // Tao's default Raw Input registration can starve keytap's Windows
    // low-level keyboard hook while the WebView has focus. Filtering device
    // events removes that registration; VoicePaste does not consume them.
    #[cfg(target_os = "windows")]
    let builder = builder.device_event_filter(tauri::DeviceEventFilter::Always);

    builder
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![]),
        ))
        .plugin(tauri_plugin_process::init())
        .setup(move |app| {
            app.manage(feedback::FeedbackWindowState::default());
            // Only the installed release updates itself.
            #[cfg(desktop)]
            if production {
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
            }

            // Managed state for pending update
            app.manage(updater::PendingUpdate(std::sync::Mutex::new(None)));

            // Resolve data directories
            let data_dir = app
                .path()
                .app_data_dir()
                .expect("Failed to resolve app data dir");
            let resource_dir = app
                .path()
                .resource_dir()
                .expect("Failed to resolve resource dir");

            // Ensure data directory exists
            std::fs::create_dir_all(&data_dir).ok();

            // Initialize the global logger first so every later step (registry
            // bootstrap, 1.x migration, config load) emits visible logs.
            let log_path = data_dir.join("voicepaste.log");
            let voice_logger = logger::VoiceLogger::new(log_path.clone());
            let log_level = if cfg!(debug_assertions) {
                log::LevelFilter::Debug
            } else {
                log::LevelFilter::Info
            };
            log::set_boxed_logger(Box::new(voice_logger)).expect("Failed to set global logger");
            log::set_max_level(log_level);

            // Convert persisted data before runtime config loading. A failed import
            // or schema upgrade retains the original data and stops startup instead
            // of reading it with new semantics.
            // Only the installed release imports an Electron 1.x installation.
            let legacy = production.then(migration::detect_legacy_dir).flatten();
            migration::run(&data_dir, &resource_dir, legacy.as_deref())
                .map_err(std::io::Error::other)?;

            // Initialize services
            let config_manager = config::ConfigManager::new(&data_dir, &resource_dir);
            let stats_service = stats::StatsService::new(&data_dir);
            let hotword_manager = hotword::HotwordManager::new(&data_dir, &resource_dir);

            // Read startup config before config_manager is moved into app state.
            let startup_config = config_manager.load_config().ok();
            let hotkey_mode = startup_config
                .as_ref()
                .map(|c| c.app.hotkey_mode.clone())
                .unwrap_or_else(|| "toggle".to_string());
            let initial_theme = startup_config
                .as_ref()
                .map(|c| c.app.theme.as_str())
                .unwrap_or("system")
                .to_string();
            let initial_language = startup_config
                .as_ref()
                .map(|c| lang::Language::resolve(&c.app.language))
                .unwrap_or(lang::Language::En);

            let app_state = create_app_state(
                config_manager,
                hotword_manager,
                log_path,
                stats_service,
                initial_language,
            );
            app.manage(app_state);

            // Recording state toggle (used by global shortcut handler)
            app.manage(RecordingState(std::sync::Mutex::new(false)));

            // Hotkey mode: "toggle" or "hold"
            app.manage(HotkeyMode(std::sync::Mutex::new(hotkey_mode)));

            // Active prompt ID for the current recording session (None = main hotkey)
            app.manage(ActivePromptId(std::sync::Mutex::new(None)));

            commands::apply_app_theme(app.handle(), &initial_theme);

            log_app!(info, "Setup complete");
            log_app!(debug, "data_dir: {:?}", data_dir);
            log_app!(debug, "resource_dir: {:?}", resource_dir);

            // Setup overlay window properties
            overlay::setup_overlay_window(app);

            // Mirror every overlay:event to the native macOS renderer (no-op on Windows).
            // The backend already emits these for the WebView; we tap the same stream so
            // the native AppKit pill stays in sync without touching each emit site.
            let overlay_handle = app.handle().clone();
            app.listen_any("overlay:event", move |event| {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(event.payload()) {
                    overlay::handle_event(&overlay_handle, &value);
                }
            });

            // Setup system tray
            setup_tray(app, initial_language)?;

            // Setup global hotkeys via keytap
            log_app!(debug, "Setting up global hotkeys (keytap)...");
            hotkey::setup_keytap_hotkeys(app.handle())?;
            log_app!(info, "Global hotkeys ready");

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_config,
            commands::get_app_language,
            commands::get_overlay_layout_metrics,
            commands::complete_overlay_hide,
            commands::get_audio_config_defaults,
            commands::get_settings_data,
            commands::save_config_object,
            commands::load_prompts,
            commands::save_prompts,
            commands::load_builtin_prompts,
            commands::get_stats,
            commands::get_history_page,
            commands::delete_history,
            commands::retry_history_transcription,
            commands::retry_latest_failed_transcription,
            commands::retry_pending_polish,
            commands::regenerate_history_transcription,
            commands::repolish_history_entry,
            commands::send_diagnostic,
            commands::get_microphone_status,
            commands::open_microphone_settings,
            commands::request_microphone_access,
            commands::get_accessibility_status,
            commands::open_accessibility_settings,
            commands::reinit_hotkey,
            commands::record_hotkey,
            commands::validate_hotkey_settings,
            commands::select_sound_file,
            commands::play_recording_preview,
            commands::stop_recording_preview,
            commands::get_log_path,
            feedback::get_feedback_environment,
            feedback::get_feedback_log,
            feedback::submit_feedback,
            feedback::set_feedback_draft_active,
            commands::get_config_path,
            commands::load_hotwords,
            commands::save_hotwords,
            commands::load_builtin_hotwords,
            commands::get_model_registry,
            commands::get_downloaded_models,
            commands::download_model,
            commands::delete_model,
            commands::delete_local_asr_model,
            model_test::test_model,
            model_test::cancel_model_test,
            commands::list_llm_models,
            commands::list_asr_models,
            commands::record_auto_reasoning_step,
            #[cfg(desktop)]
            updater::check_for_update,
            #[cfg(desktop)]
            updater::download_and_install_update,
        ])
        .build(context)
        .expect("error while building tauri application")
        .run(|app, event| match event {
            RunEvent::Exit => log::logger().flush(),
            RunEvent::Ready => {
                // Position the overlay after the event loop is fully initialized,
                // avoiding "Window move completed without beginning" on macOS.
                overlay::position_overlay(app);
                // Create settings after configuration is available, then bring it to front.
                platform::show_settings(app);
            }
            // macOS: dock icon click while the app is already running — re-show
            // and activate settings (restoring it from minimize, or rebuilding it
            // if the user had closed the window).
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => {
                platform::show_settings(app);
            }
            RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::ThemeChanged(theme),
                ..
            } if label == "settings" => {
                let state = app.state::<app_state::AppHandle>();
                if let Ok(config) = state.config_manager.load_config() {
                    if config.app.theme == "system" {
                        let resolved = if theme == tauri::Theme::Light { "light" } else { "dark" };
                        platform::sync_settings_background(app, resolved);
                    }
                }
            }
            RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "settings" => {
                if app.state::<feedback::FeedbackWindowState>().0.load(std::sync::atomic::Ordering::Relaxed) {
                    api.prevent_close();
                    if let Some(window) = app.get_webview_window("settings") {
                        let _ = window.hide();
                    }
                }
                // Clean windows close to release WebView memory; feedback drafts stay
                // hidden until the tray or dock reopens the existing settings window.
                platform::set_dock_visible(false);
            }
            RunEvent::ExitRequested { code, api, .. }
                // Keep the app running in the tray for user-initiated window closes,
                // but allow tray "quit" to call app.exit(0).
                if code.is_none() =>
            {
                api.prevent_exit();
            }
            _ => {}
        });
}

/// Build the tray menu for a UI language. Kept separate so the menu can be
/// rebuilt when the language changes (`rebuild_tray_menu`).
fn build_tray_menu(
    app: &tauri::AppHandle,
    lang: crate::lang::Language,
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    let (settings_label, quit_label) = match lang {
        crate::lang::Language::ZhCn => ("设置", "退出"),
        crate::lang::Language::En => ("Settings", "Quit"),
    };
    let settings_item = MenuItem::with_id(app, "settings", settings_label, true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", quit_label, true, None::<&str>)?;
    Menu::with_items(app, &[&settings_item, &separator, &quit_item])
}

/// Rebuild the tray menu after a language change. Menu item ids are stable, so
/// the existing `on_menu_event` handler keeps working untouched.
pub(crate) fn rebuild_tray_menu(app: &tauri::AppHandle, lang: crate::lang::Language) {
    let menu = match build_tray_menu(app, lang) {
        Ok(menu) => menu,
        Err(e) => {
            log_tray!(error, "failed to rebuild tray menu: {e}");
            return;
        }
    };
    if let Some(tray) = app.try_state::<tauri::tray::TrayIcon<tauri::Wry>>() {
        if let Err(e) = tray.set_menu(Some(menu)) {
            log_tray!(error, "failed to apply tray menu: {e}");
        }
    }
}

/// Setup the system tray icon with menu items.
fn setup_tray(app: &mut App, language: lang::Language) -> Result<(), Box<dyn std::error::Error>> {
    let menu = build_tray_menu(app.handle(), language)?;
    let icon = Image::from_bytes(include_bytes!("../icons/trayTemplate.png"))?;

    let tray = TrayIconBuilder::with_id("main-tray")
        .icon(icon)
        .icon_as_template(true)
        .tooltip("VoicePaste")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "settings" => {
                log_tray!(debug, "Settings clicked");
                platform::show_settings(app);
            }
            "quit" => {
                log_tray!(debug, "Quit clicked");
                app.exit(0);
            }
            _ => {}
        })
        .build(app)?;

    // Keep the tray icon alive for the app's lifetime.
    app.manage(tray);

    Ok(())
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn only_the_dev_identifier_starts_a_debug_build_and_only_the_release_one_is_production() {
        assert_eq!(startup(true, DEV_IDENTIFIER), Some(false));
        for other in [
            RELEASE_IDENTIFIER,
            "com.yolanda.VoicePaste.dev",
            "com.example.test",
        ] {
            assert_eq!(startup(true, other), None, "{other}");
        }
        assert_eq!(startup(false, RELEASE_IDENTIFIER), Some(true));
        for other in [DEV_IDENTIFIER, "com.yolanda.VoicePaste", "com.example.test"] {
            assert_eq!(startup(false, other), Some(false), "{other}");
        }
    }
}
