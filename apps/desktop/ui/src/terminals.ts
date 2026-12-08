// The Terminals window's entry: the page, wired to the app's commands, and the Update control.
import { startPage } from './terminals/page'
import { tauriBackend } from './terminals-tauri'
import { startUpdateControl } from './update'
import { tauriUpdates } from './update-tauri'

startPage(tauriBackend)
startUpdateControl(document, tauriUpdates)
