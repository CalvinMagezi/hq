//! Which programs, with which words, are ordinary work inside a project: building, testing,
//! checking, installing what the project names, running its own scripts.
//!
//! A list of shapes, like `class.rs`, only wider: a program nobody listed is not ordinary, and
//! neither is a listed one whose words publish, deploy, sign in, reach a person or a host, install
//! for the whole computer or name a place outside the project folder.

use super::super::probe::{inside_path, plain};

/// Words that publish, deploy, sign in or reach out, wherever they stand in the command.
const NEVER: &[&str] = &[
    "sudo",
    "su",
    "doas",
    "ssh",
    "scp",
    "sftp",
    "rsync",
    "nc",
    "ncat",
    "curl",
    "wget",
    "publish",
    "deploy",
    "release",
    "login",
    "logout",
    "adduser",
    "token",
    "yank",
    "unpublish",
    "deprecate",
    "owner",
    "eval",
    "exec",
    "dlx",
    "npx",
    "bunx",
    "pnpx",
];

/// Words that, in the name of a script or a make target, mean it reaches the live system.
const LIVE: &[&str] = &["prod", "production", "live", "rollout", "rollback", "ship"];

/// Tools that only read, test or tidy the project's own files. What follows them is a filter, a
/// path or a flag, so a word such as `login` there names a test, not a sign-in.
const CHECKS: &[&str] = &[
    "pytest",
    "ruff",
    "black",
    "isort",
    "mypy",
    "pyright",
    "tox",
    "nox",
    "tsc",
    "vue-tsc",
    "svelte-check",
    "eslint",
    "oxlint",
    "prettier",
    "stylelint",
    "biome",
    "vitest",
    "jest",
    "mocha",
    "ava",
    "cspell",
    "knip",
    "shellcheck",
    "shfmt",
    "bats",
    "actionlint",
    "markdownlint",
    "swiftlint",
    "swiftformat",
    "ktlint",
    "rubocop",
    "rspec",
    "phpunit",
    "golangci-lint",
    "gofmt",
    "rustfmt",
    "ctest",
    "ninja",
];

/// Build tools and what they may be asked for. An empty list takes any words.
const BUILDERS: &[(&str, &[&str])] = &[
    ("cmake", &[]),
    ("webpack", &[]),
    ("rollup", &[]),
    ("esbuild", &[]),
    ("tsup", &[]),
    ("tailwindcss", &[]),
    ("vite", &["build"]),
    ("next", &["build", "lint", "typegen"]),
    ("astro", &["build", "check"]),
    ("storybook", &["build"]),
    ("playwright", &["test"]),
    ("cypress", &["run"]),
    ("turbo", &["run", "build", "test", "lint", "typecheck"]),
    (
        "nx",
        &["run", "run-many", "affected", "build", "test", "lint"],
    ),
    ("convex", &["codegen"]),
    ("prisma", &["generate", "format", "validate"]),
    ("drizzle-kit", &["generate", "check"]),
    ("graphql-codegen", &[]),
];

/// Scripts a package manager runs by their name alone (`pnpm lint`).
const SCRIPTS: &[&str] = &[
    "build",
    "test",
    "lint",
    "typecheck",
    "type-check",
    "check",
    "fmt",
    "format",
    "codegen",
    "generate",
    "clean",
    "dev",
    "start",
];

fn tokens(w: &str) -> impl Iterator<Item = String> + '_ {
    w.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Whether a word publishes, deploys, signs in or reaches out, also inside a path or a flag:
/// `scripts/release.sh`, `--token=x`. `--release` is the build profile, not a release.
fn reaches_out(w: &str) -> bool {
    w != "--release" && tokens(w).any(|t| NEVER.contains(&t.as_str()))
}

fn quiet(rest: &[&str]) -> bool {
    !rest.iter().any(|w| reaches_out(w))
}

/// The name of a script or target, which must not mean the live system either.
fn own_script(w: &str) -> bool {
    plain(w)
        && !w.starts_with('-')
        && !reaches_out(w)
        && !tokens(w).any(|t| LIVE.contains(&t.as_str()))
}

/// A word that names no place outside the project folder `cwd` (see `class::stays_inside`): a full
/// path is fine when it lies in it.
fn inside(w: &str, cwd: &str) -> bool {
    let value = if w.starts_with('-') {
        w.split_once('=').map_or("", |(_, v)| v)
    } else {
        w
    };
    let value = below(value, cwd).unwrap_or(value);
    !value.starts_with(['/', '~']) && value.split('/').all(|c| c != "..")
}

/// `path` as it reads from `cwd`, when it is a full path inside it.
pub(super) fn below<'a>(path: &'a str, cwd: &str) -> Option<&'a str> {
    path.strip_prefix(cwd.trim_end_matches('/'))?
        .strip_prefix('/')
        .filter(|rest| !rest.is_empty())
}

/// Tool arguments: plain words that stay inside the folder, fetch nothing by address and do not
/// name another program to run.
fn tame(rest: &[&str], cwd: &str) -> bool {
    rest.iter().all(|w| {
        plain(w)
            && inside(w, cwd)
            && !w.contains("://")
            && !(w.starts_with("--config")
                || w.starts_with("--exec")
                || w.starts_with("-exec")
                || w.starts_with("--prefix")
                || w.starts_with("--registry")
                || *w == "-C")
    })
}

/// The words after a tool of [`CHECKS`]: anything printable, since no shell reads it, that stays
/// inside the folder.
fn filters(rest: &[&str], cwd: &str) -> bool {
    rest.iter().all(|w| {
        !w.is_empty()
            && w.chars().count() <= 300
            && !w.chars().any(char::is_control)
            && inside(w, cwd)
            && !w.starts_with("--exec")
    })
}

/// Whether installing this way changes the computer and not only the project.
fn for_the_computer(rest: &[&str]) -> bool {
    rest.iter()
        .any(|w| matches!(*w, "-g" | "--global" | "--user" | "--system" | "--root"))
}

/// The program's own name, whether it was written `gradlew`, `./gradlew` or by its full path in
/// the project (the only way `host_run` takes one). `None` for a program of the computer named by
/// its path, which the owner is asked about as ever.
fn program<'a>(first: &'a str, cwd: &str) -> Option<(&'a str, bool)> {
    let own = below(first, cwd).or_else(|| first.strip_prefix("./"));
    match own {
        Some(path) => inside_path(path).then(|| (path.rsplit('/').next().unwrap_or(path), true)),
        None => (!first.contains('/') && !first.starts_with('~')).then_some((first, false)),
    }
}

/// Whether `argv`, run in `cwd`, is ordinary work inside that project.
pub(super) fn ordinary(argv: &[&str], cwd: &str) -> bool {
    let Some((first, rest)) = argv.split_first() else {
        return false;
    };
    let Some((name, own)) = program(first, cwd) else {
        return false;
    };
    let any = |subs: &[&str]| rest.first().is_some_and(|s| subs.contains(s));
    let work = |ok: bool| ok && quiet(rest) && tame(rest, cwd);
    if CHECKS.contains(&name) {
        return filters(rest, cwd);
    }
    if let Some((_, subs)) = BUILDERS.iter().find(|(b, _)| *b == name) {
        return work(subs.is_empty() || any(subs));
    }
    match name {
        "cargo" => cargo(rest, cwd),
        "npm" | "pnpm" | "yarn" | "bun" => js(name, rest, cwd),
        "npx" | "bunx" | "pnpx" => run_tool(rest, cwd),
        "tsx" | "ts-node" => work(rest.first().is_some_and(|s| script_file(s, cwd, &["ts"]))),
        "go" => work(any(&[
            "build", "test", "vet", "run", "fmt", "generate", "mod", "work",
        ])),
        "pip" | "pip3" => {
            work(any(&["install", "list", "freeze", "check"])) && !for_the_computer(rest)
        }
        "uv" | "poetry" | "pdm" => {
            work(any(&[
                "sync", "add", "remove", "lock", "run", "install", "update",
            ])) && !for_the_computer(rest)
        }
        "bundle" => work(any(&["install", "check", "update"])),
        "mix" => work(any(&["deps.get", "compile", "test", "format"])),
        "flutter" => work(any(&["build", "test", "analyze", "pub", "clean"])),
        "dart" => work(any(&["analyze", "test", "format", "pub", "run", "compile"])),
        "dotnet" => work(any(&["build", "test", "restore", "format", "run", "clean"])),
        "composer" => work(any(&["install", "update", "dump-autoload"])),
        "docker" => docker(rest, cwd),
        "make" | "just" => {
            rest.iter()
                .filter(|w| !w.starts_with('-') && !w.contains('='))
                .all(|w| own_script(w))
                && work(true)
        }
        // A task's name joins its words (`publishToMavenLocal`), so it is looked for inside them.
        "gradle" | "gradlew" | "mvn" | "mvnw" => {
            let sends = |w: &str| {
                let w = w.to_ascii_lowercase();
                w.contains("publish") || w.contains("deploy") || w.contains("upload")
            };
            !rest.iter().any(|w| sends(w)) && work(true)
        }
        "xcodebuild" => quiet(rest) && filters(rest, cwd) && !rest.contains(&"-exportArchive"),
        "swift" => work(any(&["build", "test", "run", "package"])),
        "python" | "python3" => python(rest, cwd),
        "node" => work(
            rest.first()
                .is_some_and(|s| script_file(s, cwd, &["js", "mjs", "cjs"])),
        ),
        "deno" => work(any(&["test", "check", "lint", "fmt"])),
        // A script of the project: `bash scripts/x.sh`.
        "bash" | "sh" | "zsh" => work(rest.first().is_some_and(|s| {
            script_file(s, cwd, &["sh", "bash", "zsh"])
                || ["gradlew", "mvnw"].contains(&s.trim_start_matches("./"))
        })),
        _ => own && own_script(below(first, cwd).unwrap_or(first)) && work(true),
    }
}

/// A script file of the project, by one of `endings`.
fn script_file(w: &str, cwd: &str, endings: &[&str]) -> bool {
    let path = below(w, cwd).unwrap_or(w).trim_start_matches("./");
    inside_path(path)
        && own_script(path)
        && path
            .rsplit_once('.')
            .is_some_and(|(_, ending)| endings.contains(&ending))
}

fn python(rest: &[&str], cwd: &str) -> bool {
    match rest.split_first() {
        Some((&"-m", [module, tail @ ..])) => match *module {
            "pytest" | "unittest" | "ruff" | "black" | "mypy" => filters(tail, cwd),
            "pip" | "venv" | "build" | "compileall" => {
                quiet(tail) && tame(tail, cwd) && !for_the_computer(tail)
            }
            _ => false,
        },
        Some((script, tail)) => script_file(script, cwd, &["py"]) && quiet(tail) && tame(tail, cwd),
        None => false,
    }
}

fn cargo(rest: &[&str], cwd: &str) -> bool {
    let rest = match rest.split_first() {
        Some((w, tail)) if w.starts_with('+') && plain(w) => tail,
        _ => rest,
    };
    let Some((sub, tail)) = rest.split_first() else {
        return false;
    };
    let configured = tail
        .iter()
        .any(|w| w.starts_with("--config") || w.starts_with("-Z"));
    match *sub {
        // What follows these names a crate, a target or a test.
        "build" | "check" | "test" | "clippy" | "doc" | "fmt" | "tree" | "bench" | "nextest" => {
            !configured && filters(tail, cwd)
        }
        "run" | "fetch" | "add" | "remove" | "update" | "clean" | "metadata" | "fix"
        | "generate-lockfile" | "xtask" => quiet(tail) && tame(tail, cwd),
        _ => false,
    }
}

/// `docker build`, looking at what runs, and `docker compose` for the project's own services.
/// Nothing that pushes an image, runs one by hand, or removes a volume (which holds data).
fn docker(rest: &[&str], cwd: &str) -> bool {
    let removes = |w: &&str| matches!(*w, "-v" | "--volumes" | "--rmi" | "--push" | "--output");
    let ok = match rest {
        ["build", ..] | ["ps", ..] | ["images", ..] | ["logs", ..] => true,
        ["compose", sub, ..] => matches!(
            *sub,
            "up" | "build" | "ps" | "logs" | "stop" | "start" | "restart" | "pull" | "down"
        ),
        _ => false,
    };
    ok && !rest.iter().any(removes) && quiet(rest) && tame(rest, cwd)
}

/// A tool of the project started through a runner (`npx vitest run`, `pnpm exec tsc`). Only a tool
/// this file names: a runner given any other name fetches and runs whatever is published under it.
fn run_tool(rest: &[&str], cwd: &str) -> bool {
    let rest = match rest {
        ["--no-install" | "--yes" | "-y" | "--", tail @ ..] => tail,
        _ => rest,
    };
    rest.first().is_some_and(|tool| {
        (CHECKS.contains(tool)
            || BUILDERS.iter().any(|(b, _)| b == tool)
            || matches!(*tool, "tsx" | "ts-node"))
            && ordinary(rest, cwd)
    })
}

fn js(manager: &str, rest: &[&str], cwd: &str) -> bool {
    let Some(rest) = after_flags(manager, rest, cwd) else {
        return false;
    };
    let Some((sub, tail)) = rest.split_first() else {
        // `yarn` alone installs.
        return manager == "yarn";
    };
    let words = |tail: &[&str]| quiet(tail) && tame(tail, cwd);
    match *sub {
        "install" | "i" | "ci" | "add" | "remove" | "rm" | "uninstall" | "update" | "up"
        | "upgrade" | "dedupe" | "prune" | "audit" | "outdated" | "ls" | "list" | "why" => {
            words(tail) && !for_the_computer(tail)
        }
        "run" | "run-script" => match tail.split_first() {
            Some((script, args)) => own_script(script) && words(args),
            None => true,
        },
        "test" | "t" => filters(tail, cwd),
        "exec" | "x" | "dlx" => run_tool(tail, cwd),
        script if SCRIPTS.contains(&script) => words(tail),
        // `pnpm vitest` and `yarn tsc` start the project's own tool.
        _ if manager != "npm" => run_tool(rest, cwd),
        _ => false,
    }
}

/// `rest` without the flags a package manager takes before its command: which package of the
/// project, how to print. `None` for a folder outside the project.
fn after_flags<'a>(manager: &str, rest: &'a [&'a str], cwd: &str) -> Option<&'a [&'a str]> {
    let mut rest = rest;
    loop {
        rest = match rest {
            [
                "-r" | "--recursive" | "--silent" | "-s" | "--if-present" | "--parallel"
                | "--stream" | "-ws" | "--workspaces",
                tail @ ..,
            ] => tail,
            ["-w", tail @ ..] if manager == "pnpm" => tail,
            ["--filter" | "-F" | "--workspace" | "-w", name, tail @ ..] if filter(name) => tail,
            ["workspace", name, tail @ ..] if manager == "yarn" && filter(name) => tail,
            ["-C" | "--dir" | "--cwd", dir, tail @ ..] => {
                let dir = below(dir, cwd).unwrap_or(dir);
                if !inside_path(dir) {
                    return None;
                }
                tail
            }
            [flag, tail @ ..]
                if flag
                    .strip_prefix("--filter=")
                    .or_else(|| flag.strip_prefix("--workspace="))
                    .is_some_and(filter) =>
            {
                tail
            }
            _ => return Some(rest),
        };
    }
}

/// Which package of the project: `@app/web`, `./packages/*`, `web...`.
fn filter(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && !name.starts_with(['-', '/', '~'])
        && !name.split('/').any(|c| c == "..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@/._-*{}!^[]".contains(c))
}
