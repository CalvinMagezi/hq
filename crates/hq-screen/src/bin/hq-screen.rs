//! The Windows side of a PC whose HQ host runs in WSL2 (`hq_screen`'s `link.rs`): it runs in the
//! signed-in person's session, connects to the host on this machine and does the looking and
//! clicking.
//!
//!     hq-screen install [--distro <name>]   set up, start now and at each sign-in
//!     hq-screen run                         what the sign-in entry starts
//!     hq-screen uninstall                   stop, and take the sign-in entry away

// Started at sign-in: no console window may appear.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod windows_side {
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use serde_json::{Value, json};
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::w;

    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const ENTRY: &str = "HQ Screen";
    const EXE: &str = "hq-screen.exe";
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn home() -> Result<PathBuf, String> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        Ok(PathBuf::from(local).join("hq-screen"))
    }

    /// Runs a Windows program without a window of its own.
    fn quiet(program: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    }

    /// Ends every other copy of this program.
    fn stop_others() {
        let not_me = format!("PID ne {}", std::process::id());
        let _ = quiet("taskkill.exe", &["/F", "/IM", EXE, "/FI", &not_me]);
    }

    /// Runs `hq host windows-screen <what>` in WSL.
    fn in_wsl(distro: Option<&str>, what: &str) -> Result<std::process::Output, String> {
        let command = format!("hq host windows-screen {what}");
        let mut args = Vec::new();
        if let Some(distro) = distro {
            args.extend(["-d", distro]);
        }
        args.extend(["-e", "bash", "-lc", &command]);
        quiet("wsl.exe", &args).map_err(|e| format!("could not run wsl.exe: {e}"))
    }

    /// Asks HQ in WSL for the port and where its key is.
    fn ask_wsl(distro: Option<&str>) -> Result<(u64, String), String> {
        let out = in_wsl(distro, "json")?;
        let text = String::from_utf8_lossy(&out.stdout);
        let answer: Option<Value> = text
            .lines()
            .rev()
            .find_map(|line| serde_json::from_str(line.trim()).ok());
        answer
            .filter(|_| out.status.success())
            .and_then(|a| Some((a["port"].as_u64()?, a["key_file"].as_str()?.to_string())))
            .ok_or_else(|| {
                format!(
                    "HQ in WSL did not answer. Install or update HQ there first, then run this \
                     again. It said: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )
            })
    }

    fn install(distro: Option<&str>) -> Result<(), String> {
        let (port, key_file) = ask_wsl(distro)?;
        let dir = home()?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        stop_others();
        let installed = dir.join(EXE);
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        if !same_file(&me, &installed) {
            // A copy that is still ending can be renamed, though not overwritten.
            let old = dir.join("hq-screen.old");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(&installed, &old);
            std::fs::copy(&me, &installed)
                .map_err(|e| format!("could not copy the program: {e}"))?;
        }
        let link = json!({ "port": port, "key_file": key_file });
        std::fs::write(dir.join("link.json"), link.to_string()).map_err(|e| e.to_string())?;
        let entry = format!("\"{}\" run", installed.display());
        let added = quiet(
            "reg.exe",
            &[
                "add", RUN_KEY, "/v", ENTRY, "/t", "REG_SZ", "/d", &entry, "/f",
            ],
        );
        if !added.is_ok_and(|o| o.status.success()) {
            return Err("could not add the sign-in entry".into());
        }
        Command::new(&installed)
            .arg("run")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(DETACHED_PROCESS)
            .spawn()
            .map_err(|e| format!("could not start it: {e}"))?;
        println!("Started. Looking at the screen from HQ once, to be sure it works...");
        test(distro)?;
        println!(
            "Done. HQ can now be asked to see and control this PC's screen; it still asks you \
             before it does. It starts again each time you sign in. To stop: hq-screen uninstall"
        );
        Ok(())
    }

    /// Has HQ look at the screen through the program just started. An HQ too old to test says so,
    /// which is not a failure of this install.
    fn test(distro: Option<&str>) -> Result<(), String> {
        let out = in_wsl(distro, "test")?;
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if out.status.success() {
            return Ok(());
        }
        if said.contains("takes nothing or `off`") {
            println!("HQ in WSL is too old to test this. Update it, then ask it to look once.");
            return Ok(());
        }
        Err(said.trim().to_string())
    }

    fn same_file(a: &Path, b: &Path) -> bool {
        matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
    }

    fn run() -> Result<(), String> {
        // SAFETY: a named mutex, held until the process ends: one helper per signed-in session.
        unsafe {
            let held = CreateMutexW(None, true, w!("Local\\HQScreenHelper"));
            if held.is_err() || GetLastError() == ERROR_ALREADY_EXISTS {
                return Ok(());
            }
        }
        let link = std::fs::read(home()?.join("link.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .ok_or("not set up: run hq-screen install")?;
        let port = link["port"].as_u64().and_then(|p| u16::try_from(p).ok());
        let port = port.ok_or("link.json has no port: run hq-screen install")?;
        let key_file = PathBuf::from(link["key_file"].as_str().unwrap_or_default());
        hq_screen::run_helper(
            port,
            move || hq_screen::read_link_file(&key_file).map(|f| f.key),
            hq_screen::call,
        );
        Ok(())
    }

    fn uninstall() -> Result<(), String> {
        let _ = quiet("reg.exe", &["delete", RUN_KEY, "/v", ENTRY, "/f"]);
        stop_others();
        let _ = std::fs::remove_file(home()?.join("link.json"));
        println!("HQ's screen program is stopped and will not start at sign-in.");
        Ok(())
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        if args != ["run"] {
            // Built without a console: borrow the one that started us, to be heard.
            // SAFETY: no pointers; without a parent console it only returns an error.
            let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        }
        let result = match args.as_slice() {
            ["install"] => install(None),
            ["install", "--distro", distro] => install(Some(distro)),
            ["run"] => run(),
            ["uninstall"] => uninstall(),
            _ => Err("usage: hq-screen install [--distro <name>] | uninstall".into()),
        };
        if let Err(why) = result {
            eprintln!("{why}");
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
fn main() {
    windows_side::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hq-screen is the Windows side of HQ's screen control: see docs/SCREEN_CONTROL.md");
    std::process::exit(1);
}
