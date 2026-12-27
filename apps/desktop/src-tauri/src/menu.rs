//! The menu bar, built from the model in `hq_desktop::menu`. Without it macOS shows Tauri's default
//! menu, which has no Reload: Cmd-R did nothing and the HQ view kept running whatever build it
//! first loaded. HQ's items act on its web view, the Terminal items on the Terminals page.

use crate::workspace::TERMINALS;
use hq_desktop::Desktop;
use hq_desktop::deskbar;
use hq_desktop::menu::{Action, Route, find, name, route, sections};
use hq_desktop::talk;
use hq_desktop::terminals::menu as terminals;
use hq_desktop::view_menu;
use hq_desktop::workspace::View;
use std::sync::Arc;
use tauri::menu::{
    AboutMetadataBuilder, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tauri::{AppHandle, Emitter, Manager, Wry};

/// Asks the updater to look now; the sidebar's Update control shows what it finds.
const CHECK_UPDATES_ID: &str = "hq_check_updates";
/// Opens the sidebar's list of which build each piece on this Mac runs.
const VERSIONS_ID: &str = "hq_versions";

/// The app's own menu, Edit (copy and paste need it), the model's menus, then Window.
pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    let info = app.package_info();
    menu.append(&Submenu::with_items(
        app,
        info.name.clone(),
        true,
        &[
            &PredefinedMenuItem::about(app, None, Some(about()))?,
            &MenuItem::with_id(
                app,
                CHECK_UPDATES_ID,
                "Check for Updates…",
                true,
                None::<&str>,
            )?,
            &MenuItem::with_id(
                app,
                VERSIONS_ID,
                "Versions on This Mac…",
                true,
                None::<&str>,
            )?,
            &MenuItem::with_id(
                app,
                deskbar::MENU_ID,
                deskbar::MENU_LABEL,
                true,
                Some(deskbar::MENU_ACCELERATOR),
            )?,
            &MenuItem::with_id(
                app,
                talk::MENU_ID,
                hq_desktop::words::word("talk_title"),
                true,
                Some(talk::MENU_ACCELERATOR),
            )?,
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
        if section.title == "hub_menu_view" {
            for item in view_menu::items() {
                submenu.append(&MenuItem::with_id(
                    app,
                    item.id,
                    item.label,
                    true,
                    Some(item.accelerator),
                )?)?;
            }
        }
        // The system items the default menu kept in these two.
        let tail: Option<Box<dyn IsMenuItem<Wry>>> = match section.title {
            // Cmd W closes the pane while the Terminals window has the keyboard, else the window.
            "hub_menu_file" => Some(Box::new(MenuItem::with_id(
                app,
                terminals::CLOSE_ID,
                terminals::CLOSE_LABEL,
                true,
                Some(terminals::CLOSE_ACCELERATOR),
            )?)),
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
    let terminal = Submenu::new(app, "Terminal", true)?;
    for item in terminals::items() {
        terminal.append(&MenuItem::with_id(
            app,
            item.id,
            item.label,
            true,
            Some(item.accelerator),
        )?)?;
    }
    menu.append(&terminal)?;
    let window = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &MenuItem::with_id(
                app,
                terminals::SHOW_ID,
                terminals::SHOW_LABEL,
                true,
                Some(terminals::SHOW_ACCELERATOR),
            )?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::bring_all_to_front(app, None)?,
        ],
    )?;
    // macOS lists the open windows in the menu it knows as the Window menu.
    #[cfg(target_os = "macos")]
    window.set_as_windows_menu_for_nsapp()?;
    menu.append(&window)?;
    Ok(menu)
}

/// What the About panel says: this build's release name and commit, from the same variables the
/// updater uses. A build from source has neither and shows the crate's version.
fn about() -> tauri::menu::AboutMetadata<'static> {
    let (version, commit) = (option_env!("HQ_BUILD_VERSION"), option_env!("HQ_GIT_SHA"));
    AboutMetadataBuilder::new()
        .name(Some("AgentHQ"))
        .version(Some(version.unwrap_or(env!("CARGO_PKG_VERSION"))))
        .short_version(commit.map(|c| c.chars().take(7).collect::<String>()))
        .build()
}

/// Tells the Terminals page which command was chosen, showing it first when a covering view
/// (HQ's web app or the control page) is in front.
fn send_to_terminals(app: &AppHandle, command: terminals::Command) {
    let app = app.clone();
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    tauri::async_runtime::spawn(async move {
        if !command.stays_in_view()
            && let Err(e) = crate::workspace::show_view(&app, &desktop, View::Terminals).await
        {
            eprintln!("menu: could not show the terminals: {e}");
            return;
        }
        let _ = app.emit_to(TERMINALS, "terminals-command", command.name());
    });
}

fn show(app: &AppHandle, view: View) {
    let app = app.clone();
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = crate::workspace::show_view(&app, &desktop, view).await {
            eprintln!("menu: could not show the view: {e}");
        }
    });
}

/// Runs one of the model's items. Ids the model does not know (the system items) are not ours.
pub fn handle(app: &AppHandle, event: MenuEvent) {
    let id = event.id().0.as_str();
    if crate::tray::handle(app, id) {
        return;
    }
    if id == CHECK_UPDATES_ID {
        app.state::<Arc<hq_desktop::update::Updater>>().check_now();
        bring_window(app);
        let _ = app.emit_to(TERMINALS, "update-check", ());
        return;
    }
    if id == VERSIONS_ID {
        bring_window(app);
        let _ = app.emit_to(TERMINALS, "update-versions", ());
        return;
    }
    if id == deskbar::MENU_ID {
        tauri::async_runtime::spawn(crate::deskbar::toggle(app.clone()));
        return;
    }
    if id == talk::MENU_ID {
        return crate::talk_window::open(app);
    }
    if id == terminals::SHOW_ID {
        show(app, View::Terminals);
        return;
    }
    if let Some(item) = terminals::find(id) {
        if item.command == terminals::Command::ToggleSidebar {
            fold_or_bold(app);
        } else {
            send_to_terminals(app, item.command);
        }
        return;
    }
    if id == terminals::CLOSE_ID {
        close(app);
        return;
    }
    if let Some(item) = view_menu::find(id) {
        run_view_item(app, item.command);
        return;
    }
    let Some(item) = find(id) else {
        return;
    };
    match route(item.action, &crate::workspace::current(app)) {
        Route::Page => tell_page(app, item.action),
        Route::Terminals(command) => {
            let _ = app.emit_to(TERMINALS, "terminals-command", command);
        }
        Route::Open(path) => {
            let app = app.clone();
            let desktop = app.state::<Arc<Desktop>>().inner().clone();
            tauri::async_runtime::spawn(async move {
                match crate::workspace::show_main(&app, &desktop, path).await {
                    Ok(()) => tell_page(&app, item.action),
                    Err(e) => eprintln!("menu: could not open {path}: {e}"),
                }
            });
        }
        Route::Nothing => {}
    }
}

/// Does in HQ's web page what an item asks of it.
fn tell_page(app: &AppHandle, action: Action) {
    let script = match action {
        Action::Go(_) => None,
        Action::Web(event) => hq_desktop::menu::web_event_script(event),
        Action::Reload => Some(hq_desktop::menu::RELOAD_SCRIPT.to_string()),
    };
    if let (Some(view), Some(script)) = (app.get_webview(crate::workspace::MAIN), script) {
        let _ = view.eval(script);
    }
}

/// Opens the window, or brings it forward: an item whose answer shows in the sidebar needs one.
fn bring_window(app: &AppHandle) {
    if let Err(e) = crate::workspace::build(app) {
        eprintln!("menu: could not open the window: {e}");
    }
}

/// Cmd W closes the pane while the terminals are showing, and the covering view otherwise. It is
/// for the window with the keyboard: over the desk bar it puts the bar away, over the talk window it
/// closes that one, and with the window
/// minimized or closed it does nothing, rather than end a shell nobody is looking at.
fn close(app: &AppHandle) {
    if crate::talk_window::close_if_in_front(app) {
        return;
    }
    let in_front = app
        .get_window(crate::workspace::WINDOW)
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    if !in_front {
        return crate::deskbar::dismiss(app);
    }
    match crate::workspace::current(app) {
        View::Terminals => send_to_terminals(app, terminals::Command::ClosePane),
        _ => show(app, View::Terminals),
    }
}

/// Cmd B: bold in a note being written, else it folds or opens the sidebar.
fn fold_or_bold(app: &AppHandle) {
    let page = matches!(crate::workspace::current(app), View::Web(_))
        .then(|| app.get_webview(crate::workspace::MAIN))
        .flatten();
    let Some(page) = page else {
        return send_to_terminals(app, terminals::Command::ToggleSidebar);
    };
    let handle = app.clone();
    let asked = page.eval_with_callback(hq_desktop::menu::BOLD_SCRIPT, move |took| {
        if took != "true" {
            send_to_terminals(&handle, terminals::Command::ToggleSidebar);
        }
    });
    if asked.is_err() {
        send_to_terminals(app, terminals::Command::ToggleSidebar);
    }
}

/// Runs one of the View items on the HQ web view. The zoom keys go to the Terminals page when it
/// is in front (they change the terminals' text size there); nothing else happens while another
/// page is in front: the keys are for the page being looked at.
fn run_view_item(app: &AppHandle, command: view_menu::Command) {
    use view_menu::Command;
    let current = crate::workspace::current(app);
    if current == View::Terminals {
        if let Some(name) = command.terminals_name() {
            let _ = app.emit_to(TERMINALS, "terminals-command", name);
        }
        return;
    }
    if !matches!(current, View::Web(_)) {
        return;
    }
    let Some(view) = app.get_webview(crate::workspace::MAIN) else {
        return;
    };
    let script = match command {
        Command::HardReload => view_menu::HARD_RELOAD_SCRIPT,
        Command::Back => view_menu::BACK_SCRIPT,
        Command::Forward => view_menu::FORWARD_SCRIPT,
        Command::ZoomIn | Command::ZoomOut | Command::ZoomReset => {
            return crate::workspace::zoom_main(app, command);
        }
    };
    let _ = view.eval(script);
}
