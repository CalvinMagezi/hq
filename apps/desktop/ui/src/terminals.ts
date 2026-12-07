// The Terminals window's entry: the page, wired to the app's commands.
import { startPage } from './terminals/page'
import { tauriBackend } from './terminals-tauri'

startPage(tauriBackend)
