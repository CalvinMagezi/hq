//! The commands the Terminals window can call. Each is a thin call into `hq_desktop::terminals`,
//! run off the async runtime because they wait on sockets and git. The list is mirrored in
//! `build.rs` and `capabilities/terminals.json`, and a test in `hq-desktop` checks the three agree.

use hq_desktop::Desktop;
use hq_desktop::terminals::app::{Action, App as Terminals, View};
use std::sync::Arc;
use tauri::State;

type Term<'a> = State<'a, Arc<Terminals>>;
type Reply<T> = Result<T, String>;

fn shown(e: impl std::fmt::Display) -> String {
    hq_desktop::plain::words(&format!("{e:#}"))
}

/// Runs a blocking call on a thread of its own and hands back what it returned.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Reply<T> + Send + 'static) -> Reply<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(shown)?
}

/// Makes sure the terminal host runs; starts it, detached, when it does not.
#[tauri::command]
pub async fn terminals_start(desktop: State<'_, Arc<Desktop>>, term: Term<'_>) -> Reply<()> {
    let program = desktop.program();
    let term = term.inner().clone();
    blocking(move || term.start(&program).map(|_| ()).map_err(shown)).await
}

/// The layout, each space's branch, and what the host knows of every pane.
#[tauri::command]
pub async fn terminals_view(term: Term<'_>) -> Reply<View> {
    let term = term.inner().clone();
    blocking(move || Ok(term.view())).await
}

/// One edit to the layout. Returns the view after it.
#[tauri::command]
pub async fn terminals_act(term: Term<'_>, action: Action) -> Reply<View> {
    let term = term.inner().clone();
    blocking(move || term.act(action).map_err(shown)).await
}

/// Shows a pane: starts its shell when needed, then streams its screen and output as
/// `terminal-event`s.
#[tauri::command]
pub async fn terminal_open(term: Term<'_>, pane: String, rows: u16, cols: u16) -> Reply<()> {
    let term = term.inner().clone();
    blocking(move || term.open(&pane, rows, cols).map_err(shown)).await
}

/// Typing, as the terminal produced it.
#[tauri::command]
pub async fn terminal_input(term: Term<'_>, pane: String, data: String) -> Reply<()> {
    let term = term.inner().clone();
    blocking(move || term.input(&pane, data.as_bytes()).map_err(shown)).await
}

#[tauri::command]
pub async fn terminal_resize(term: Term<'_>, pane: String, rows: u16, cols: u16) -> Reply<()> {
    let term = term.inner().clone();
    blocking(move || term.resize(&pane, rows, cols).map_err(shown)).await
}

/// Ends the view of a pane; its shell keeps running.
#[tauri::command]
pub async fn terminal_detach(term: Term<'_>, pane: String) -> Reply<()> {
    let term = term.inner().clone();
    blocking(move || {
        term.detach(&pane);
        Ok(())
    })
    .await
}

/// Folders that start with what was typed, for the new-space field.
#[tauri::command]
pub async fn terminals_complete(term: Term<'_>, typed: String) -> Reply<Vec<String>> {
    let term = term.inner().clone();
    blocking(move || Ok(term.complete(&typed))).await
}

/// The Mac's folder panel for a new space. `None` when the person cancels. The panel is modal, so it
/// can stay open as long as they like.
#[tauri::command]
pub async fn terminals_choose_folder(term: Term<'_>) -> Reply<Option<String>> {
    let term = term.inner().clone();
    blocking(move || term.choose_folder()).await
}

/// Shows a space's folder in Finder.
#[tauri::command]
pub async fn terminals_reveal(term: Term<'_>, space: String) -> Reply<()> {
    let term = term.inner().clone();
    blocking(move || term.reveal(&space)).await
}

/// Opens a web link clicked in a terminal, in the default browser. Only http and https open.
#[tauri::command]
pub async fn terminals_open_url(term: Term<'_>, url: String) -> Reply<()> {
    let term = term.inner().clone();
    blocking(move || term.open_url(&url)).await
}

/// Uncommitted changes in a desk's folder, for the End desk dialog.
#[tauri::command]
pub async fn desk_changes(
    term: Term<'_>,
    pane: String,
) -> Reply<hq_desktop::terminals::git::DeskChanges> {
    let term = term.inner().clone();
    blocking(move || term.desk_changes(&pane)).await
}

/// What is left of the allowance of the agent in the focused pane, read by this computer's own
/// host from the agent's own login. The window names the agent kind, never a lane or a path.
#[tauri::command]
pub async fn agent_usage(term: Term<'_>, agent: String) -> Reply<hq_desktop::hub_read::Json> {
    let term = term.inner().clone();
    blocking(move || term.agent_usage(&agent)).await
}

/// Shows one view of the stage: `terminals`, `hub` or `web:/chat`. Anything else is refused.
#[tauri::command]
pub async fn workspace_show(
    app: tauri::AppHandle,
    desktop: State<'_, Arc<Desktop>>,
    view: String,
) -> Reply<()> {
    let view = hq_desktop::workspace::View::parse(&view).ok_or("that is not a view")?;
    crate::workspace::show_view(&app, &desktop, view).await
}

/// Tells the shell how wide the sidebar is, so the covering views start where it ends. Returns the
/// width that was used (the page's own is made usable first).
#[tauri::command]
pub async fn workspace_sidebar(app: tauri::AppHandle, width: f64) -> Reply<f64> {
    Ok(crate::workspace::set_sidebar(&app, width))
}

/// Which view the stage shows now, in the words `workspace_show` takes. The page asks once it is
/// listening, because the shell may have restored a view before the page could hear about it. It is
/// also told how many things wait in HQ, for the same reason.
#[tauri::command]
pub async fn workspace_current(app: tauri::AppHandle) -> Reply<String> {
    // The page that asks is just starting: tell it what waits in HQ too.
    crate::notify::tell_sidebar(&app);
    Ok(crate::workspace::current(&app).name())
}

/// One question to this machine's own HQ about a desk, with the desk's visible text. HQ answers;
/// nothing is sent to the desk.
#[tauri::command]
pub async fn hub_ask(
    desktop: State<'_, Arc<Desktop>>,
    question: String,
    screen: String,
    label: String,
) -> Reply<String> {
    desktop
        .hub_ask(&question, &screen, &label)
        .await
        .map_err(shown)
}

/// One read from this machine's own HQ (Sign-off items, desks, spend, the shift report, hosts).
/// The page names the read; the path and the token stay on this side.
#[tauri::command]
pub async fn hub_read(
    desktop: State<'_, Arc<Desktop>>,
    what: hq_desktop::hub_read::HubRead,
) -> Reply<hq_desktop::hub_read::Json> {
    desktop.hub_read(&what).await.map_err(shown)
}
