//! The menu bar, built from the model in `hq_desktop::menu`. Without it macOS shows Tauri's default
//! menu, which has no Reload: Cmd-R did nothing and the HQ window kept running whatever build it
//! first loaded. Every item acts on the HQ window, whichever window has focus.

use hq_desktop::Desktop;
use hq_desktop::menu::{Action, find, name, sections};
use std::sync::Arc;
use tauri::menu::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, Wry};

/// The app's own menu, Edit (copy and paste need it), the model's menus, then Window.
pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    let info = app.package_info();
    menu.append(&Submenu::with_items(
        app,
        info.name.clone(),
        true,
        &[
            &PredefinedMenuItem::about(app, None, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::quit(app, None)?,
        ],
    )?)?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    for (i, section) in sections().into_iter().enumerate() {
        let submenu = Submenu::new(app, name(section.title), true)?;
        for item in &section.items {
            submenu.append(&MenuItem::with_id(
                app,
                item.id,
                name(item.label),
                true,
                Some(item.accelerator),
            )?)?;
        }
        // The system items the default menu kept in these two.
        let tail: Option<Box<dyn IsMenuItem<Wry>>> = match section.title {
            "hub_menu_file" => Some(Box::new(PredefinedMenuItem::close_window(app, None)?)),
            "hub_menu_view" => Some(Box::new(PredefinedMenuItem::fullscreen(app, None)?)),
            _ => None,
        };
        if let Some(tail) = tail {
            submenu.append(&PredefinedMenuItem::separator(app)?)?;
            submenu.append(tail.as_ref())?;
        }
        menu.append(&submenu)?;
        // Edit goes right after File, where Mac apps keep it.
        if i == 0 {
            menu.append(&edit)?;
        }
    }
    menu.append(&Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?)?;
    Ok(menu)
}

/// Runs one of the model's items. Ids the model does not know (the system items) are not ours.
pub fn handle(app: &AppHandle, event: MenuEvent) {
    let Some(item) = find(event.id().0.as_str()) else {
        return;
    };
    match item.action {
        Action::Go(path) => {
            let app = app.clone();
            let desktop = app.state::<Arc<Desktop>>().inner().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = crate::show_main(&app, &desktop, path).await {
                    eprintln!("menu: could not open {path}: {e}");
                }
            });
        }
        Action::Web(event) => {
            if let (Some(window), Some(script)) = (
                app.get_webview_window(crate::MAIN),
                hq_desktop::menu::web_event_script(event),
            ) {
                let _ = window.eval(script);
            }
        }
        Action::Reload => {
            if let Some(window) = app.get_webview_window(crate::MAIN) {
                let _ = window.eval(hq_desktop::menu::RELOAD_SCRIPT);
            }
        }
    }
}
