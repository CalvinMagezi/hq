//! `hq backup pull`: copy the newest encrypted backup from a hub (the phone) to a folder on this
//! machine, so the copies live where the owner keeps them. The file is already sealed, so nothing
//! is decrypted to move it; with a key at hand it is opened and checked before it gets its name.
//! See `docs/BACKUP.md`, "Keeping the copies on a computer".

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clap::Args;
use futures::StreamExt;
use hq_backup::status::{self, Status};
use hq_core::config::{HqConfig, RemoteMcpServer};

use super::backup::SecretArgs;

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a transfer may go without a byte before it is given up and resumed next time.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const MCP_SUFFIX: &str = "/mcp";
const DEFAULT_KEEP: usize = 7;
/// Each copy that goes to the circle travels whole, so fewer of them go than are pulled.
const DEFAULT_CIRCLE_DAYS: u64 = 7;

#[derive(Args)]
pub struct PullArgs {
    /// The hub to pull from, by name (`hq bridge peers`); the only paired hub when left out
    #[arg(long)]
    pub hub: Option<String>,
    /// Where to keep the copies (default: backup.dir)
    #[arg(long, value_name = "DIR")]
    pub into: Option<PathBuf>,
    /// How many copies to keep; older ones are deleted after a new one is whole and checked
    #[arg(long, default_value_t = DEFAULT_KEEP)]
    pub keep: usize,
    #[command(flatten)]
    pub secret: SecretArgs,
    /// Do not open the copy to check it, even when a key is named or backup.key_file is set
    #[arg(long)]
    pub no_verify: bool,
    /// Also keep the newest copy in your Kibiina circle, so your other devices hold it too
    #[arg(long)]
    pub circle: bool,
    /// With --circle, send a newer copy only when it is this many days newer than the one there
    #[arg(long, value_name = "DAYS", default_value_t = DEFAULT_CIRCLE_DAYS, requires = "circle")]
    pub circle_every_days: u64,
    /// Where the kibiina program is, when it is not found by itself
    #[arg(long, value_name = "FILE", requires = "circle")]
    pub kibiina: Option<PathBuf>,
    /// Do not pull now: set this up to run every hour from now on (a login job on a Mac), with the
    /// other options given here
    #[arg(long)]
    pub schedule: bool,
}

/// What the hub says about its newest backup.
#[derive(serde::Deserialize)]
pub(crate) struct Latest {
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) modified: u64,
}

/// How a caller proves itself to the hub's backup routes: a paired computer's key, or the web
/// token a follower phone was handed.
#[derive(Clone, Copy)]
pub(crate) enum Auth<'a> {
    ApiKey(&'a str),
    Bearer(&'a str),
}

impl Auth<'_> {
    fn apply(self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self {
            Auth::ApiKey(k) => req.header("x-api-key", k),
            Auth::Bearer(t) => req.bearer_auth(t),
        }
    }
}

pub async fn run(config: &HqConfig, args: PullArgs) -> Result<()> {
    let dir = args
        .into
        .clone()
        .or_else(|| config.backup.dir.clone())
        .context("say where to keep the copies: --into <folder>, or set backup.dir")?;
    if args.keep == 0 {
        bail!("--keep must be at least 1");
    }
    ensure_private_dir(&dir).with_context(|| format!("cannot make {}", dir.display()))?;
    // Found before anything moves, so a missing program is said at once.
    let kibiina = match args.circle {
        true => Some(super::backup_circle::find(
            args.kibiina.as_deref(),
            dirs::home_dir().as_deref(),
        )?),
        false => None,
    };
    if args.schedule {
        return schedule(&args, &dir, kibiina.as_deref());
    }
    match pull(config, &args, &dir).await {
        Ok(done) => {
            record(&dir, true, &done.message, Some(&done.path), done.files);
            println!("{}", done.message);
            match kibiina {
                Some(kibiina) => keep_in_circle(&kibiina, &args, &dir, &done).await,
                None => Ok(()),
            }
        }
        Err(e) => {
            record(&dir, false, &format!("{e:#}"), None, 0);
            Err(e)
        }
    }
}

/// The pull worked, so it is recorded as such either way; a circle copy that failed is said
/// beside it and makes the command fail.
async fn keep_in_circle(kibiina: &Path, args: &PullArgs, dir: &Path, done: &Done) -> Result<()> {
    let kept = super::backup_circle::keep(kibiina, dir, &done.path, args.circle_every_days).await;
    let said = match &kept {
        Ok(said) => said.clone(),
        Err(e) => format!("The copy did not reach your circle: {e:#}"),
    };
    record(
        dir,
        true,
        &format!("{} {said}", done.message),
        Some(&done.path),
        done.files,
    );
    kept.map(|said| println!("{said}"))
}

#[cfg(unix)]
/// How often the login job asks the hub for its newest backup. It exits at once when it already
/// has it, so an hourly ask costs a short request.
const SCHEDULE_EVERY_SECS: u32 = 3600;
#[cfg(unix)]
const SCHEDULE_LABEL: &str = "com.hq.backup-pull";
#[cfg(unix)]
/// Folders macOS keeps launchd jobs from reading.
const PROTECTED_DIRS: &[&str] = &["Documents", "Desktop", "Downloads"];

#[cfg(unix)]
/// Adds `flag path` to a job's arguments, the path made absolute so the job does not depend on
/// where it was set up from, and refused when a macOS login job could not read it.
fn push_path(out: &mut Vec<String>, flag: &str, path: &Path, home: &Path) -> Result<()> {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if cfg!(target_os = "macos")
        && PROTECTED_DIRS
            .iter()
            .any(|d| path.starts_with(home.join(d)))
    {
        bail!(
            "{} is in a folder macOS keeps login jobs out of (Documents, Desktop, Downloads); \
             use a folder directly under your home folder",
            path.display()
        );
    }
    out.push(flag.to_string());
    out.push(path.to_string_lossy().into_owned());
    Ok(())
}

#[cfg(unix)]
/// The arguments the scheduled job runs `hq` with: this command without `--schedule`. A secret a
/// job cannot hold (an environment variable) is refused.
fn job_args(
    args: &PullArgs,
    dir: &Path,
    home: &Path,
    kibiina: Option<&Path>,
) -> Result<Vec<String>> {
    if args.secret.passphrase_env {
        bail!(
            "--passphrase-env cannot be scheduled: a login job has no such variable. \
             Use --key-file, --phrase-file or --passphrase-file"
        );
    }
    let mut out = vec!["backup".to_string(), "pull".to_string()];
    push_path(&mut out, "--into", dir, home)?;
    for (flag, file) in [
        ("--key-file", &args.secret.key_file),
        ("--phrase-file", &args.secret.phrase_file),
        ("--passphrase-file", &args.secret.passphrase_file),
    ] {
        if let Some(file) = file {
            push_path(&mut out, flag, file, home)?;
        }
    }
    if let Some(hub) = &args.hub {
        out.push("--hub".to_string());
        out.push(hub.clone());
    }
    out.push("--keep".to_string());
    out.push(args.keep.to_string());
    if args.no_verify {
        out.push("--no-verify".to_string());
    }
    if let Some(kibiina) = kibiina {
        out.push("--circle".to_string());
        out.push("--circle-every-days".to_string());
        out.push(args.circle_every_days.to_string());
        push_path(&mut out, "--kibiina", kibiina, home)?;
    }
    Ok(out)
}

#[cfg(unix)]
/// `hq backup pull --schedule`: a login job that pulls every hour. On a Mac it is a LaunchAgent;
/// elsewhere the command prints the cron line to add, since a timer there is the owner's choice.
fn schedule(args: &PullArgs, dir: &Path, kibiina: Option<&Path>) -> Result<()> {
    use super::host_install::{self, LaunchAgent};
    let home = host_install::home()?;
    let job = job_args(args, dir, &home, kibiina)?;
    if cfg!(target_os = "macos") {
        let refs: Vec<&str> = job.iter().map(String::as_str).collect();
        let log = home.join("Library/Logs/hq-backup-pull.log");
        let plist = LaunchAgent {
            label: SCHEDULE_LABEL,
            args: &refs,
            stdout: log.clone(),
            stderr: log.clone(),
            interval_secs: Some(SCHEDULE_EVERY_SECS),
        }
        .install()?;
        println!(
            "This computer will copy the newest backup from the phone into {} every hour, and now.\n\
             The job is {}; what it says is in {}.",
            dir.display(),
            plist.display(),
            log.display()
        );
    } else {
        let exe = std::env::current_exe().context("finding this binary")?;
        let quoted: Vec<String> = std::iter::once(exe.to_string_lossy().into_owned())
            .chain(job)
            .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
            .collect();
        println!(
            "Add this line with `crontab -e` to copy the newest backup every hour:\n\n0 * * * * {}",
            quoted.join(" ")
        );
    }
    Ok(())
}

#[cfg(not(unix))]
fn schedule(_args: &PullArgs, _dir: &Path, _kibiina: Option<&Path>) -> Result<()> {
    bail!(
        "--schedule needs macOS or Linux; schedule `hq backup pull` with this system's own scheduler"
    )
}

#[derive(Debug)]
struct Done {
    message: String,
    path: PathBuf,
    files: usize,
}

async fn pull(config: &HqConfig, args: &PullArgs, dir: &Path) -> Result<Done> {
    let hub = pick_hub(config, args.hub.as_deref())?;
    pull_with(config, args, dir, hub).await
}

async fn pull_with(
    config: &HqConfig,
    args: &PullArgs,
    dir: &Path,
    hub: RemoteMcpServer,
) -> Result<Done> {
    let base = hub
        .url
        .strip_suffix(MCP_SUFFIX)
        .unwrap_or(&hub.url)
        .trim_end_matches('/')
        .to_string();
    let key = hub
        .api_key
        .clone()
        .with_context(|| format!("the hub `{}` has no key for this machine", hub.name))?;
    let http = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .build()?;

    let latest = latest(&http, &base, Auth::ApiKey(&key), &hub.name).await?;
    if !hq_backup::is_backup_name(&latest.name) {
        bail!("the hub named a file that is not a backup: {}", latest.name);
    }
    let target = dir.join(&latest.name);
    let secret = open_with(args, config)?;

    if let Ok(meta) = std::fs::metadata(&target) {
        if meta.len() != latest.size {
            bail!(
                "{} is already here with a different size ({} bytes here, {} on the hub); \
                 it is not replaced",
                target.display(),
                meta.len(),
                latest.size
            );
        }
        return Ok(Done {
            message: format!("Already have {} ({} bytes).", latest.name, latest.size),
            path: target,
            files: 0,
        });
    }

    let partial = dir.join(format!(".{}.partial", latest.name));
    download(&http, &base, Auth::ApiKey(&key), &latest, &partial).await?;

    // A copy that does not open stays out of the folder under the name of a backup.
    let mut files = 0;
    let mut opened = "";
    if let Some(secret) = &secret {
        match hq_backup::verify_limited(&partial, secret, None) {
            Ok(manifest) => {
                files = manifest.files.len();
                opened = ", opened and checked";
            }
            Err(e) => {
                let _ = std::fs::remove_file(&partial);
                return Err(anyhow::Error::new(e).context(format!(
                    "{} arrived whole but does not open with this key",
                    latest.name
                )));
            }
        }
    }
    set_written(&partial, latest.modified);
    std::fs::rename(&partial, &target)
        .with_context(|| format!("could not put {} in place", target.display()))?;
    let removed = hq_backup::prune(dir, args.keep, Some(&target))
        .map(|r| r.len())
        .unwrap_or(0);
    hq_backup::sweep_partials(dir);
    let note = if secret.is_none() {
        " (not opened: no key given here, so it was not checked)"
    } else {
        ""
    };
    Ok(Done {
        message: format!(
            "Pulled {} ({} bytes{opened}) from {}; kept the newest {}, removed {removed}.{note}",
            latest.name, latest.size, hub.name, args.keep
        ),
        path: target,
        files,
    })
}

/// The hub to pull from: the named one, else the one `task_peer` names, else the only hub.
fn pick_hub(config: &HqConfig, name: Option<&str>) -> Result<RemoteMcpServer> {
    let setups = hq_db::bridge_setup::setups_of(config);
    let remotes = config.remote_mcp_with(hq_db::bridge_setup::hub_remotes(&setups));
    let hubs = hq_db::bridge_setup::hub_remotes(&setups);
    let pool: Vec<&RemoteMcpServer> = remotes
        .iter()
        .filter(|r| hubs.iter().any(|h| h.name == r.name))
        .collect();
    match name {
        Some(name) => pool
            .into_iter()
            .find(|r| r.name == name)
            .cloned()
            .with_context(|| format!("no paired hub is named `{name}` (see `hq bridge peers`)")),
        None => match pool.as_slice() {
            [one] => Ok((*one).clone()),
            [] => {
                bail!("this machine is not paired with a hub that gave it a key (`hq bridge join`)")
            }
            many => bail!(
                "paired with {} hubs; name one with --hub ({})",
                many.len(),
                many.iter()
                    .map(|r| r.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
    }
}

/// The key to check the copy with, if one is named or configured.
fn open_with(args: &PullArgs, config: &HqConfig) -> Result<Option<hq_backup::Secret>> {
    if args.no_verify {
        return Ok(None);
    }
    let s = &args.secret;
    let named = s.key_file.is_some()
        || s.phrase_file.is_some()
        || s.passphrase_file.is_some()
        || s.passphrase_env;
    if !named && config.backup.key_file.is_none() {
        return Ok(None);
    }
    super::backup::secret(s, config).map(Some)
}

pub(crate) async fn latest(
    http: &reqwest::Client,
    base: &str,
    auth: Auth<'_>,
    hub: &str,
) -> Result<Latest> {
    let res = auth
        .apply(http.get(format!("{base}/backup/latest")))
        .timeout(IDLE_TIMEOUT)
        .send()
        .await
        .with_context(|| {
            format!(
                "could not reach the hub `{hub}` (is `hq bridge serve` running and the hub awake?)"
            )
        })?;
    match res.status().as_u16() {
        200 => Ok(res
            .json()
            .await
            .context("the hub's answer was not what a backup listing looks like")?),
        401 => bail!(
            "the hub `{hub}` refused this machine's key (a hub on an older build has no backup route yet; update it)"
        ),
        404 => bail!(
            "the hub `{hub}` has no backup yet (turn backups on there first), or has no backup folder"
        ),
        other => bail!("the hub `{hub}` answered {other}"),
    }
}

/// Fetches `latest` into `partial`, continuing from what an earlier try left, and checks the
/// size before returning.
pub(crate) async fn download(
    http: &reqwest::Client,
    base: &str,
    auth: Auth<'_>,
    latest: &Latest,
    partial: &Path,
) -> Result<()> {
    let mut have = std::fs::metadata(partial).map(|m| m.len()).unwrap_or(0);
    if have > latest.size {
        std::fs::remove_file(partial)?;
        have = 0;
    }
    if have < latest.size {
        let mut req = auth.apply(http.get(format!("{base}/backup/file/{}", latest.name)));
        if have > 0 {
            req = req.header("range", format!("bytes={have}-"));
        }
        let res = req.send().await.context("the transfer could not start")?;
        let resumed = match res.status().as_u16() {
            200 => false,
            206 => true,
            other => bail!("the hub answered {other} for the backup file"),
        };
        let mut file = open_partial(partial, resumed)?;
        let mut stream = res.bytes_stream();
        loop {
            match tokio::time::timeout(IDLE_TIMEOUT, stream.next()).await {
                Err(_) => {
                    bail!("the transfer stalled; the next run continues from where it stopped")
                }
                Ok(None) => break,
                Ok(Some(chunk)) => {
                    file.write_all(&chunk.context("the transfer was cut")?)?;
                }
            }
        }
        file.sync_all()?;
    }
    let got = std::fs::metadata(partial)?.len();
    if got != latest.size {
        bail!(
            "got {got} of {} bytes; the next run continues from where it stopped",
            latest.size
        );
    }
    Ok(())
}

fn open_partial(path: &Path, append: bool) -> Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true);
    if append {
        options.append(true);
    } else {
        options.truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

/// Gives the copy the time the hub wrote it, so "how old is my newest backup" stays true.
pub(crate) fn set_written(path: &Path, seconds: u64) {
    let when = UNIX_EPOCH + Duration::from_secs(seconds);
    if when <= SystemTime::now()
        && let Ok(file) = std::fs::OpenOptions::new().write(true).open(path)
    {
        let _ = file.set_modified(when);
    }
}

pub(crate) fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

fn record(dir: &Path, ok: bool, message: &str, path: Option<&Path>, files: usize) {
    let s = Status {
        finished: chrono::Utc::now().to_rfc3339(),
        ok,
        message: message.to_string(),
        path: path.map(|p| p.display().to_string()),
        files,
        left_out: 0,
    };
    if let Err(e) = status::write(dir, &s) {
        eprintln!("could not record the result in {}: {e}", dir.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_backup::{Argon2Cost, BackupOptions, Secret};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    const NAME: &str = "hq-backup-20261203T100000Z.hqbak";

    #[cfg(unix)]
    fn pull_args(into: &str, key: Option<&str>) -> PullArgs {
        PullArgs {
            hub: None,
            into: Some(PathBuf::from(into)),
            keep: 7,
            secret: SecretArgs {
                key_file: key.map(PathBuf::from),
                phrase_file: None,
                passphrase_file: None,
                passphrase_env: false,
            },
            no_verify: false,
            circle: false,
            circle_every_days: DEFAULT_CIRCLE_DAYS,
            kibiina: None,
            schedule: true,
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_scheduled_job_is_the_same_pull_with_full_paths_and_no_schedule_flag() {
        let args = pull_args("/h/hq-backups", Some("/h/hq-backup.key"));
        let job = job_args(&args, Path::new("/h/hq-backups"), Path::new("/h"), None).unwrap();
        assert_eq!(
            job,
            [
                "backup",
                "pull",
                "--into",
                "/h/hq-backups",
                "--key-file",
                "/h/hq-backup.key",
                "--keep",
                "7"
            ]
        );
        assert!(!job.iter().any(|a| a == "--schedule"));
    }

    #[cfg(unix)]
    #[test]
    fn the_scheduled_job_keeps_putting_the_copy_in_the_circle() {
        let mut args = pull_args("/h/hq-backups", None);
        args.circle = true;
        args.circle_every_days = 2;
        let job = job_args(
            &args,
            Path::new("/h/hq-backups"),
            Path::new("/h"),
            Some(Path::new("/h/.local/bin/kibiina")),
        )
        .unwrap();
        assert!(
            job.ends_with(&[
                "--circle".to_string(),
                "--circle-every-days".to_string(),
                "2".to_string(),
                "--kibiina".to_string(),
                "/h/.local/bin/kibiina".to_string(),
            ]),
            "{job:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_secret_a_job_cannot_hold_is_refused() {
        let mut args = pull_args("/h/hq-backups", None);
        args.secret.passphrase_env = true;
        let err = job_args(&args, Path::new("/h/hq-backups"), Path::new("/h"), None).unwrap_err();
        assert!(
            err.to_string()
                .contains("--passphrase-env cannot be scheduled")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_folder_a_mac_login_job_cannot_read_is_refused_with_what_to_do() {
        let args = pull_args("/h/Documents/backups", None);
        let err = job_args(
            &args,
            Path::new("/h/Documents/backups"),
            Path::new("/h"),
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("directly under your home folder"));
    }

    /// A hub that serves `body`, honouring `Range: bytes=N-` like the real route.
    struct Hub(Vec<u8>);
    impl Respond for Hub {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let from = req
                .headers
                .get("range")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("bytes="))
                .and_then(|v| v.strip_suffix('-'))
                .and_then(|v| v.parse::<usize>().ok());
            match from {
                Some(n) => ResponseTemplate::new(206).set_body_bytes(self.0[n..].to_vec()),
                None => ResponseTemplate::new(200).set_body_bytes(self.0.clone()),
            }
        }
    }

    fn make_backup(work: &Path, key: &Path) -> Vec<u8> {
        let vault = work.join("vault");
        std::fs::create_dir_all(vault.join("Notebooks")).unwrap();
        std::fs::write(vault.join("Notebooks/a.md"), "hello\n").unwrap();
        std::fs::create_dir_all(vault.join("_data")).unwrap();
        let db = vault.join("_data/vault.db");
        drop(hq_db::Database::open(&db).unwrap());
        Secret::generate_key_file(key).unwrap();
        let out = work.join("made.hqbak");
        hq_backup::create(&BackupOptions {
            vault: &vault,
            db: &db,
            config_file: None,
            out: &out,
            secret: &Secret::key_file(key).unwrap(),
            hq_version: "test",
            cost: Argon2Cost::default(),
            verify: false,
        })
        .unwrap();
        std::fs::read(out).unwrap()
    }

    async fn hub_serving(body: Vec<u8>, modified: u64) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/backup/latest"))
            .and(header("x-api-key", "hqd_k"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": NAME, "size": body.len(), "modified": modified
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/backup/file/{NAME}")))
            .respond_with(Hub(body))
            .mount(&server)
            .await;
        server
    }

    fn config_for(server: &MockServer) -> HqConfig {
        HqConfig {
            remote_mcp: vec![RemoteMcpServer {
                name: "phone".into(),
                url: format!("{}/mcp", server.uri()),
                api_key: Some("hqd_k".into()),
                live_user_turn_only: true,
            }],
            ..Default::default()
        }
    }

    fn args(into: &Path, key: Option<&Path>) -> PullArgs {
        PullArgs {
            hub: Some("phone".into()),
            into: Some(into.to_path_buf()),
            keep: 2,
            secret: SecretArgs {
                key_file: key.map(Path::to_path_buf),
                phrase_file: None,
                passphrase_file: None,
                passphrase_env: false,
            },
            no_verify: false,
            circle: false,
            circle_every_days: DEFAULT_CIRCLE_DAYS,
            kibiina: None,
            schedule: false,
        }
    }

    /// `pick_hub` reads hubs from pairing, so a hand-written `remote_mcp` entry is not enough.
    /// Tests call `pull_from` with the entry directly.
    async fn pull_from(server: &MockServer, a: &PullArgs, dir: &Path) -> Result<Done> {
        let config = config_for(server);
        let hub = config.remote_mcp[0].clone();
        pull_with(&config, a, dir, hub).await
    }

    #[tokio::test]
    async fn a_pulled_backup_opens_keeps_the_hubs_time_and_a_second_pull_does_nothing() {
        let work = tempfile::tempdir().unwrap();
        let key = work.path().join("k.key");
        let body = make_backup(work.path(), &key);
        let written = 1_796_000_000;
        let server = hub_serving(body.clone(), written).await;
        let into = work.path().join("copies");
        ensure_private_dir(&into).unwrap();

        let done = pull_from(&server, &args(&into, Some(&key)), &into)
            .await
            .unwrap();
        assert!(
            done.message.contains("opened and checked"),
            "{}",
            done.message
        );
        assert_eq!(done.files, 1);
        let copy = into.join(NAME);
        assert_eq!(std::fs::read(&copy).unwrap(), body);
        let modified = std::fs::metadata(&copy).unwrap().modified().unwrap();
        assert_eq!(
            modified.duration_since(UNIX_EPOCH).unwrap().as_secs(),
            written
        );
        assert!(!into.join(format!(".{NAME}.partial")).exists());

        let again = pull_from(&server, &args(&into, Some(&key)), &into)
            .await
            .unwrap();
        assert!(again.message.starts_with("Already have"));
    }

    #[tokio::test]
    async fn a_cut_transfer_resumes_and_a_wrong_key_leaves_no_backup_behind() {
        let work = tempfile::tempdir().unwrap();
        let key = work.path().join("k.key");
        let body = make_backup(work.path(), &key);
        let server = hub_serving(body.clone(), 1_796_000_000).await;
        let into = work.path().join("copies");
        ensure_private_dir(&into).unwrap();

        // An earlier run got the first half.
        std::fs::write(
            into.join(format!(".{NAME}.partial")),
            &body[..body.len() / 2],
        )
        .unwrap();
        pull_from(&server, &args(&into, Some(&key)), &into)
            .await
            .unwrap();
        assert_eq!(std::fs::read(into.join(NAME)).unwrap(), body);

        let other = work.path().join("wrong.key");
        Secret::generate_key_file(&other).unwrap();
        let fresh = work.path().join("fresh");
        ensure_private_dir(&fresh).unwrap();
        let err = pull_from(&server, &args(&fresh, Some(&other)), &fresh)
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("does not open"), "{err:#}");
        assert!(!fresh.join(NAME).exists());
        assert!(!fresh.join(format!(".{NAME}.partial")).exists());
    }

    #[tokio::test]
    async fn without_a_key_the_copy_is_kept_and_says_it_was_not_checked() {
        let work = tempfile::tempdir().unwrap();
        let key = work.path().join("k.key");
        let body = make_backup(work.path(), &key);
        let server = hub_serving(body, 1_796_000_000).await;
        let into = work.path().join("copies");
        ensure_private_dir(&into).unwrap();
        let done = pull_from(&server, &args(&into, None), &into).await.unwrap();
        assert!(done.message.contains("not opened"), "{}", done.message);
        assert!(into.join(NAME).exists());
    }

    #[tokio::test]
    async fn a_refusing_hub_is_reported_and_recorded_as_a_failure() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        let work = tempfile::tempdir().unwrap();
        let into = work.path().join("copies");
        ensure_private_dir(&into).unwrap();
        let err = pull_from(&server, &args(&into, None), &into)
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("refused this machine's key"));
    }

    #[test]
    fn the_result_lands_in_the_status_file_the_doctor_reads() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), true, "ok", Some(&dir.path().join(NAME)), 3);
        let s = status::read(dir.path()).unwrap();
        assert!(s.ok);
        assert_eq!(s.files, 3);
        record(dir.path(), false, "no hub", None, 0);
        assert!(!status::read(dir.path()).unwrap().ok);
    }
}
