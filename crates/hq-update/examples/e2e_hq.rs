//! A small stand-in for the `hq` binary, used only by `scripts/ci/update-e2e.sh`.
//!
//! It carries the real updater (`hq_update::cli::run`, the same call `hq update` makes) and the
//! hidden `update-db` command, and answers the other commands the updater runs against the
//! installed program (`install`, `install --upgrade`, `notify-restart`) with just enough to let a
//! release go through. Its version comes from the environment at build time, so the end-to-end
//! script can build one program per fake release without compiling the whole of HQ each time:
//!
//!   E2E_VERSION=1.0.0-main.2 E2E_SHA=<40 hex> E2E_BUILT=2026-01-01T00:00:00Z \
//!     cargo build -p hq-update --example e2e_hq
//!
//! Nothing here ships. The real glue is `crates/hq-cli/src/commands/update.rs`; if that grows
//! beyond turning flags into `CliArgs`, mirror the change here.

#[cfg(unix)]
fn main() {
    use hq_update::cli::{BuildIdentity, CliArgs, Mode};

    const VERSION: &str = match option_env!("E2E_VERSION") {
        Some(v) => v,
        None => "0.0.0-unset",
    };
    const SHA: &str = match option_env!("E2E_SHA") {
        Some(v) => v,
        None => "0000000000000000000000000000000000000000",
    };
    const BUILT: &str = match option_env!("E2E_BUILT") {
        Some(v) => v,
        None => "1970-01-01T00:00:00Z",
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => println!("hq {VERSION} ({SHA} {BUILT})"),
        Some("update-db") => match hq_update::dbops::run_command(&args[1..]) {
            Ok(out) => println!("{out}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        // `hq install` scaffolds the vault: a folder and a database with a few schema rows.
        Some("install") if args.len() == 1 => {
            let vault = std::env::var("HQ_VAULT_PATH").expect("HQ_VAULT_PATH is set");
            let data = std::path::Path::new(&vault).join("_data");
            std::fs::create_dir_all(&data).expect("create the data folder");
            let db = rusqlite::Connection::open(data.join("vault.db")).expect("open the database");
            db.execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_version (version TEXT);
                 INSERT INTO schema_version VALUES ('1'), ('2'), ('3');",
            )
            .expect("write the schema rows");
        }
        Some("install" | "notify-restart") => {}
        Some("update") => {
            let mut cli = CliArgs {
                mode: Mode::Check,
                channel: None,
                pin: None,
                dry_run: false,
                json: false,
                force: false,
                restore_db: false,
                conf: None,
            };
            let mut rest = args[1..].iter();
            while let Some(flag) = rest.next() {
                match flag.as_str() {
                    "--check" => cli.mode = Mode::Check,
                    "--apply" => cli.mode = Mode::Apply,
                    "--rollback" => cli.mode = Mode::Rollback,
                    "--restore-db" => cli.restore_db = true,
                    "--dry-run" => cli.dry_run = true,
                    "--force" => cli.force = true,
                    "--json" => cli.json = true,
                    "--channel" => cli.channel = rest.next().cloned(),
                    "--pin" => cli.pin = rest.next().cloned(),
                    "--conf" => cli.conf = rest.next().map(Into::into),
                    "--help" => return,
                    other => {
                        eprintln!("e2e_hq: unknown update flag {other}");
                        std::process::exit(2);
                    }
                }
            }
            let ident = BuildIdentity {
                version: VERSION.to_string(),
                git_sha: SHA.to_string(),
                embedded_pubkey: None,
            };
            let code = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("build the runtime")
                .block_on(hq_update::cli::run(cli, ident));
            std::process::exit(code);
        }
        other => {
            eprintln!("e2e_hq: not a command this stand-in answers: {other:?}");
            std::process::exit(2);
        }
    }
}

#[cfg(not(unix))]
fn main() {}
