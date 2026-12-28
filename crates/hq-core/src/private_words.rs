//! What HQ never writes into a public repository on the owner's behalf: the words on the owner's
//! private list, and what this machine gives away about them (their home folder, the name a Mac
//! took from its owner). The list is a file outside every repository,
//! one regular expression per line, matched whatever the letter case; the repository's own git
//! hooks and CI read the same one (`scripts/personal-data-scan.sh`).
//!
//! A second file beside it, `task-words`, holds the wording of the owner's tasks that are not about
//! the one repository it names (`scripts/task-words.py` writes it from a live HQ). It counts only
//! there ([`PrivateWords::for_repo`]): a task about another project is that project's own business.
//!
//! A finding never repeats the word: the message goes to a model, a log and sometimes a card.

use regex::{RegexSet, RegexSetBuilder};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Where the list is when `AGENT_HQ_DENYLIST` does not say.
const LIST_IN_HOME: &str = ".config/agent-hq/denylist";
/// Where the tasks' wording is when `AGENT_HQ_TASK_WORDS` does not say.
const TASK_WORDS_IN_HOME: &str = ".config/agent-hq/task-words";
/// How many words in a row have to be a task's own. `scripts/task-words.py` cuts by the same number.
const TASK_RUN: usize = 5;
/// The first line of the tasks' wording names the repository it is kept out of.
const TASK_REPO: &str = "# repo: ";
/// Account names that say nothing about a person.
const PLAIN_ACCOUNTS: [&str; 10] = [
    "root", "user", "username", "ubuntu", "debian", "admin", "runner", "hq", "git", "home",
];
/// A Mac puts its owner's first name in front of one of these.
const MAC_NAMES: [&str; 4] = ["-macbook", "-imac", "-mac-mini", "-mac-studio"];

/// Compressed formats: their bytes are not words, and a short word turns up in them by chance.
const NOT_TEXT: [&str; 14] = [
    "png", "jpg", "jpeg", "gif", "webp", "ico", "mp4", "mov", "woff", "woff2", "pdf", "zip", "gz",
    "jar",
];

#[derive(Debug, Clone, Default)]
pub struct PrivateWords {
    set: RegexSet,
    tasks: Option<TaskWords>,
    /// Whether the text at hand is on its way to the repository `tasks` is kept out of.
    tasks_count: bool,
}

#[derive(Debug, Clone)]
struct TaskWords {
    repo: String,
    runs: HashSet<String>,
}

impl TaskWords {
    /// `text` is the repository line and then `<task id><tab><five words>` on each line.
    fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let repo = lines
            .next()
            .and_then(|l| l.strip_prefix(TASK_REPO))
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .ok_or("the list of task wording does not name its repository")?;
        let mut runs = HashSet::new();
        for (i, line) in lines.enumerate() {
            let run = line.split_once('\t').map(|(_, run)| run);
            let run = run.filter(|r| r.split(' ').count() == TASK_RUN);
            let run =
                run.ok_or_else(|| format!("line {} of the list of task wording is broken", i + 2))?;
            runs.insert(run.to_string());
        }
        Ok(Self {
            repo: repo.to_string(),
            runs,
        })
    }

    fn found_in(&self, line: &str) -> bool {
        let line = line.to_ascii_lowercase();
        let words: Vec<&str> = line
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        words
            .windows(TASK_RUN)
            .any(|run| self.runs.contains(&run.join(" ")))
    }
}

impl PrivateWords {
    /// The owner's list and what this machine knows about them. An error means the list is there
    /// and could not be used, so a caller about to publish stops instead of publishing unchecked.
    pub fn load() -> Result<Self, String> {
        let home = dirs::home_dir();
        let read = |var: &str, in_home: &str, what: &str| {
            let Some(path) = path_of(var, home.as_deref(), in_home) else {
                return Ok(String::new());
            };
            match std::fs::read_to_string(&path) {
                Ok(text) => Ok(text),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
                Err(e) => Err(format!("{what} cannot be read ({})", e.kind())),
            }
        };
        let list = read("AGENT_HQ_DENYLIST", LIST_IN_HOME, "the private list")?;
        let tasks = read(
            "AGENT_HQ_TASK_WORDS",
            TASK_WORDS_IN_HOME,
            "the list of task wording",
        )?;
        let host = hostname::get()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::new(&list, &machine_words(home.as_deref(), &host))?.with_task_words(&tasks)
    }

    /// Adds the wording of the owner's tasks. It counts once [`Self::for_repo`] says so.
    pub fn with_task_words(mut self, text: &str) -> Result<Self, String> {
        if !text.is_empty() {
            self.tasks = Some(TaskWords::parse(text)?);
        }
        Ok(self)
    }

    /// The same words for text on its way to `slug` (`owner/name`).
    pub fn for_repo(mut self, slug: &str) -> Self {
        self.tasks_count = self
            .tasks
            .as_ref()
            .is_some_and(|t| t.repo.eq_ignore_ascii_case(slug));
        self
    }

    /// `list` is the file's text (`#`, `!` and `%` lines are not patterns), `exact` are values
    /// matched as they are.
    pub fn new(list: &str, exact: &[String]) -> Result<Self, String> {
        let mut patterns = Vec::new();
        for (i, line) in list.lines().enumerate() {
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() || line.starts_with(['#', '!', '%']) {
                continue;
            }
            // Tested one by one so the message can say which line, and not what it holds.
            regex::Regex::new(line)
                .map_err(|_| format!("line {} of the private list is not a pattern", i + 1))?;
            patterns.push(line.to_string());
        }
        patterns.extend(exact.iter().map(|w| format!("{}\\b", regex::escape(w))));
        let set = RegexSetBuilder::new(patterns)
            .case_insensitive(true)
            .build()
            .map_err(|_| "the private list is too large to use".to_string())?;
        Ok(Self {
            set,
            ..Self::default()
        })
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && !self.tasks_count
    }

    fn found_on(&self, line: &str) -> bool {
        let tasks = self.tasks.as_ref().filter(|_| self.tasks_count);
        self.set.is_match(line) || tasks.is_some_and(|t| t.found_in(line))
    }

    pub fn found_in(&self, text: &str) -> bool {
        !self.is_empty() && text.lines().any(|l| self.found_on(l))
    }

    /// Whether `new` holds a private word on a line that `old` did not have. A file that is public
    /// with the word in it can still be edited; nothing is added to what is already out.
    pub fn added(&self, old: &str, new: &str) -> bool {
        if !self.found_in(new) {
            return false;
        }
        let had: HashSet<&str> = old.lines().collect();
        new.lines().any(|l| !had.contains(l) && self.found_on(l))
    }
}

fn path_of(var: &str, home: Option<&Path>, in_home: &str) -> Option<PathBuf> {
    match std::env::var_os(var).filter(|v| !v.is_empty()) {
        Some(path) => Some(path.into()),
        None => home.map(|h| h.join(in_home)),
    }
}

fn machine_words(home: Option<&Path>, host: &str) -> Vec<String> {
    let mut words = Vec::new();
    if let Some(home) = home
        && let Some(account) = home.file_name().and_then(|n| n.to_str())
        && !PLAIN_ACCOUNTS.contains(&account.to_ascii_lowercase().as_str())
    {
        words.push(home.to_string_lossy().into_owned());
    }
    let host = host.split('.').next().unwrap_or_default();
    let lower = host.to_ascii_lowercase();
    if MAC_NAMES.iter().any(|m| lower.contains(m)) {
        words.push(host.to_string());
    }
    words
}

/// Whether a file of this name holds words a list can be matched against.
pub fn reads_as_text(path: &str) -> bool {
    let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    !extension.is_some_and(|e| NOT_TEXT.contains(&e.as_str()))
}

/// Whether an author address may stand in a public commit: GitHub's no-reply forms, and the
/// reserved example domains. `noreply@users.noreply.github.com` is not one of them: it belongs to
/// the account called "noreply", so GitHub credits the commit to a stranger.
pub fn is_public_address(email: &str) -> bool {
    let email = email.trim().to_ascii_lowercase();
    let Some((name, domain)) = email.split_once('@') else {
        return false;
    };
    match domain {
        "users.noreply.github.com" => !name.is_empty() && name != "noreply",
        "github.com" | "anthropic.com" => name == "noreply",
        "example.com" | "example.org" | "example.net" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_matches_in_any_letter_case_and_skips_what_is_not_a_pattern() {
        let w =
            PrivateWords::new("# people\r\n\n!ok\n%ok\nzorblatt\r\nacme (ltd|inc)\n", &[]).unwrap();
        assert!(w.found_in("one\nfor ZorBlatt\n"));
        assert!(w.found_in("ACME Ltd"));
        assert!(!w.found_in("people ok\nacme\nltd"));
        assert!(
            PrivateWords::new("# only a note\n", &[])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_line_that_is_no_pattern_is_an_error_that_does_not_repeat_it() {
        let e = PrivateWords::new("fine\nzorblatt(\n", &[]).unwrap_err();
        assert!(e.contains("line 2") && !e.contains("zorblatt"), "{e}");
    }

    #[test]
    fn only_a_line_that_is_new_counts_as_added() {
        let w = PrivateWords::new("zorblatt", &[]).unwrap();
        assert!(!w.added("a\nzorblatt\n", "b\nzorblatt\n"));
        assert!(w.added("a\n", "a\nzorblatt\n"));
        assert!(w.added("zorblatt\n", "zorblatt\nzorblatt pays\n"));
    }

    #[test]
    fn a_tasks_wording_is_private_in_the_one_repository_it_names() {
        let tasks = "# repo: ana/hub\nGARDEN-004\tnorth beds flood after rain\n";
        let words = || {
            PrivateWords::new("", &[])
                .unwrap()
                .with_task_words(tasks)
                .unwrap()
        };
        let leak = "    \"Fix: North beds flood, after rain (again)\",";
        assert!(words().for_repo("Ana/Hub").found_in(leak));
        assert!(words().for_repo("ana/hub").added("", leak));
        assert!(!words().for_repo("ana/hub").is_empty());
        assert!(
            !words()
                .for_repo("ana/hub")
                .found_in("north beds flood after")
        );
        assert!(
            !words()
                .for_repo("ana/hub")
                .found_in("north beds\nflood after rain")
        );
        assert!(!words().for_repo("ana/garden").found_in(leak));
        assert!(!words().found_in(leak) && words().is_empty());
    }

    #[test]
    fn broken_task_wording_is_an_error_that_does_not_repeat_it() {
        for bad in [
            "X-1\tone two three four five\n",
            "# repo: a/b\nX-1\tzorblatt pays\n",
        ] {
            let words = PrivateWords::new("", &[]).unwrap();
            let e = words.with_task_words(bad).unwrap_err();
            assert!(!e.contains("zorblatt") && !e.contains("three"), "{e}");
        }
    }

    #[test]
    fn a_machine_gives_its_owner_away_only_when_it_carries_their_name() {
        let quill = PathBuf::from("/Users").join("quill");
        let words = machine_words(Some(&quill), concat!("Quills-Mac", "Book-Pro.lan"));
        assert_eq!(words.len(), 2);
        let w = PrivateWords::new("", &words).unwrap();
        assert!(w.found_in(&format!("see {}/notes", quill.display())));
        assert!(w.found_in("on quills-macbook-pro"));
        assert!(!w.found_in(&format!("see {}s/notes", quill.display())));
        assert!(machine_words(Some(Path::new("/root")), "hub-1").is_empty());
        assert!(machine_words(None, "").is_empty());
    }

    #[test]
    fn an_author_address_is_public_only_in_githubs_no_reply_forms() {
        for ok in [
            "1+ana@users.noreply.github.com",
            concat!("Ana@", "Users.Noreply.GitHub.com"),
            "noreply@github.com",
            "noreply@anthropic.com",
            "t@example.com",
        ] {
            assert!(is_public_address(ok), "{ok}");
        }
        for no in [
            "noreply@users.noreply.github.com",
            "@users.noreply.github.com",
            "me@quill.example",
            "ops@github.com",
            "ana",
            "",
        ] {
            assert!(!is_public_address(no), "{no}");
        }
    }
}
