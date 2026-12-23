//! The menu bar item: how many things hold work up in HQ, and a short list of them in HQ's general
//! words. It is there only while something waits. A line opens that item in HQ; answering happens
//! there, or from the notice. Its menu events come through the app's one menu handler.

use hq_desktop::Desktop;
use hq_desktop::deskbar;
use hq_desktop::waiting::TrayRow;
use hq_desktop::words::word;
use std::sync::{Arc, Mutex};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager};

const TRAY: &str = "waiting";
/// A line's menu id, before the item's own.
const ONE: &str = "waiting:";
const ALL: &str = "waiting-all";
const BAR_ON_WAIT: &str = "waiting-bar-on-wait";
/// More lines than this are a scroll nobody reads; "Needs you" shows them all.
const SHOWN: usize = 8;

/// What the menu shows now, so it is rebuilt only when that changes and an open menu stays open.
static SHOWING: Mutex<Option<(Vec<TrayRow>, bool)>> = Mutex::new(None);

/// Puts what waits in the menu bar, or takes the item away when nothing does.
pub fn show(app: &AppHandle, rows: &[TrayRow], bar_on_wait: bool) {
    let next = (rows.to_vec(), bar_on_wait);
    let Ok(mut showing) = SHOWING.lock() else {
        return;
    };
    if showing.as_ref() == Some(&next) {
        return;
    }
    if let Err(e) = draw(app, rows, bar_on_wait) {
        eprintln!("menu bar: {e}");
        return;
    }
    *showing = Some(next);
}

fn draw(app: &AppHandle, rows: &[TrayRow], bar_on_wait: bool) -> tauri::Result<()> {
    if rows.is_empty() {
        if let Some(tray) = app.tray_by_id(TRAY) {
            tray.set_visible(false)?;
        }
        return Ok(());
    }
    let menu = Menu::new(app)?;
    let item = |id: &str, label: &str| MenuItem::with_id(app, id, label, true, None::<&str>);
    menu.append(&item(ALL, &word("inbox_tab_needs"))?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    for row in rows.iter().take(SHOWN) {
        menu.append(&item(&format!("{ONE}{}", row.id), &row.label)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&item(deskbar::MENU_ID, deskbar::MENU_LABEL)?)?;
    menu.append(&CheckMenuItem::with_id(
        app,
        BAR_ON_WAIT,
        word("hub_wait_bar"),
        true,
        bar_on_wait,
        None::<&str>,
    )?)?;
    let title = format!("HQ {}", rows.len());
    match app.tray_by_id(TRAY) {
        Some(tray) => {
            tray.set_title(Some(title))?;
            tray.set_menu(Some(menu))?;
            tray.set_visible(true)?;
        }
        None => {
            TrayIconBuilder::with_id(TRAY)
                .title(title)
                .menu(&menu)
                .build(app)?;
        }
    }
    Ok(())
}

/// Takes a menu event that is the menu bar item's. False for any other.
pub fn handle(app: &AppHandle, id: &str) -> bool {
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    if id == BAR_ON_WAIT {
        let on = !desktop.settings().bar_on_wait;
        if let Err(e) = desktop.set_bar_on_wait(on) {
            eprintln!("menu bar: could not keep that choice: {e:#}");
        }
        // macOS has already flipped the tick; draw again at the next look from what was kept.
        if let Ok(mut showing) = SHOWING.lock() {
            *showing = None;
        }
        return true;
    }
    let path = match id.strip_prefix(ONE) {
        Some(item) => format!("/inbox/{item}"),
        None if id == ALL => "/inbox".to_string(),
        None => return false,
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = crate::workspace::show_main(&app, &desktop, &path).await {
            eprintln!("menu bar: could not open {path}: {e}");
        }
    });
    true
}
