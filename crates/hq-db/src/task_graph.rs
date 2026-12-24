//! Derived task relationship index (FR-069). Logically separate from the vault
//! and memory graphs: own tables (migration 063), no runtime dependency on
//! hq-memory, and every failure here degrades to plain task listing.
//!
//! Two kinds of link, never mixed. Explicit links (parent, sub-task,
//! depends_on) are read live from the task tables. Inferred links are cheap
//! deterministic similarity (TF-IDF over title and description, rarity-weighted
//! tag overlap, same initiative), stored with the evidence that produced them.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};

const MIN_SCORE: f64 = 0.2;
const MAX_EDGES_PER_TASK: usize = 10;
const WEIGHT_TEXT: f64 = 0.6;
const WEIGHT_TAGS: f64 = 0.3;
const WEIGHT_INITIATIVE: f64 = 0.1;
const TITLE_TERM_BOOST: f64 = 3.0;
const MIN_TERM_LEN: usize = 3;
const MAX_EVIDENCE_TERMS: usize = 5;
/// How far a score summed from the postings may be from the same score summed pair by pair.
const SCORE_SLACK: f64 = 1e-9;
pub const DEFAULT_SYNC_BUDGET: usize = 200;
const MAX_SYNC_ROUNDS: usize = 20;
pub const MAX_RESULTS: usize = 25;
/// A new task is called a likely duplicate at this score or above. Higher than
/// `MIN_SCORE`, which only decides what is worth showing as related.
const DUPLICATE_MIN_SCORE: f64 = 0.45;
/// Most similar open tasks, and most similar completed tasks, `similar_to_text` returns.
/// Counted apart so any number of completed lookalikes cannot hide an open one.
pub const MAX_SIMILAR: usize = 5;
/// Scored candidates looked up for status before the split, bounding the queries.
const MAX_CANDIDATES: usize = 200;
/// Completed similar tasks needed before an estimate is suggested.
const MIN_ESTIMATE_SAMPLES: usize = 2;
/// A leased time shorter than this is noise, not a sample of how long the work takes.
const MIN_SAMPLE_SECONDS: i64 = 60;
/// Suggested estimates are rounded to this many minutes.
const ESTIMATE_ROUNDING_MINUTES: i64 = 5;
const MAX_EXPLICIT: usize = 50;

pub const KIND_PARENT: &str = "parent";
pub const KIND_SUBTASK: &str = "subtask";
pub const KIND_DEPENDS_ON: &str = "depends_on";
pub const KIND_DEPENDENT: &str = "dependent";

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "into", "are", "not", "can", "all", "any",
    "task", "tasks", "should", "when", "then", "than", "has", "have", "was", "were", "will", "its",
    "our", "you", "your", "via", "per", "use", "using", "build", "make", "add", "new",
];

#[derive(Debug, Clone, Serialize)]
pub struct TaskRef {
    pub id: String,
    pub display_id: String,
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExplicitLink {
    pub kind: &'static str,
    pub task: TaskRef,
}

#[derive(Debug, Clone, Serialize)]
pub struct InferredLink {
    pub task: TaskRef,
    pub score: f64,
    /// The features behind the score: shared terms, shared tags, same initiative.
    pub evidence: Value,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncReport {
    pub tasks: usize,
    pub reindexed: usize,
    pub removed: usize,
    /// Tasks whose text changed but were not re-derived this call (budget hit).
    pub stale_remaining: usize,
}

struct Doc {
    id: String,
    initiative_id: String,
    tags: BTreeSet<String>,
    term_counts: HashMap<String, f64>,
    fingerprint: String,
}

struct Corpus {
    docs: Vec<Doc>,
    vectors: Vec<HashMap<String, f64>>,
    norms: Vec<f64>,
    tag_weight: HashMap<String, f64>,
}

fn tokenize(text: &str, boost: f64, into: &mut HashMap<String, f64>) {
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let word = word.to_lowercase();
        let has_letter = word.chars().any(|c| c.is_alphabetic());
        if word.chars().count() < MIN_TERM_LEN || !has_letter || STOPWORDS.contains(&word.as_str())
        {
            continue;
        }
        *into.entry(word).or_insert(0.0) += boost;
    }
}

/// FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
fn fnv1a(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// One live task as stored: its text and tags, before anything is tokenized.
struct Row {
    id: String,
    initiative_id: String,
    title: String,
    description: String,
    tags: BTreeSet<String>,
    fingerprint: String,
}

/// The live (not archived) tasks, with the fingerprint of the text the index is derived from.
/// Cheap: no tokenizing, so a caller that only has to learn "is anything stale" stays a read.
fn load_rows(conn: &Connection) -> Result<Vec<Row>> {
    let mut tags: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut stmt = conn.prepare("SELECT task_id, tag FROM task_tags")?;
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (task_id, tag) = row?;
        tags.entry(task_id).or_default().insert(tag.to_lowercase());
    }
    let mut stmt = conn.prepare(
        "SELECT id, initiative_id, title, COALESCE(description, '') FROM tasks \
         WHERE archived_at IS NULL ORDER BY id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, initiative_id, title, description) = row?;
        let tags = tags.remove(&id).unwrap_or_default();
        let joined_tags = tags.iter().cloned().collect::<Vec<_>>().join(",");
        let fingerprint = fnv1a(&format!(
            "{initiative_id}\n{title}\n{description}\n{joined_tags}"
        ));
        out.push(Row {
            id,
            initiative_id,
            title,
            description,
            tags,
            fingerprint,
        });
    }
    Ok(out)
}

fn doc_from_row(row: Row) -> Doc {
    let mut term_counts = HashMap::new();
    tokenize(&row.title, TITLE_TERM_BOOST, &mut term_counts);
    tokenize(&row.description, 1.0, &mut term_counts);
    Doc {
        id: row.id,
        initiative_id: row.initiative_id,
        tags: row.tags,
        term_counts,
        fingerprint: row.fingerprint,
    }
}

impl Corpus {
    fn new(docs: Vec<Doc>) -> Self {
        let n = docs.len() as f64;
        let mut term_df: HashMap<&str, f64> = HashMap::new();
        let mut tag_df: HashMap<&str, f64> = HashMap::new();
        for doc in &docs {
            for term in doc.term_counts.keys() {
                *term_df.entry(term).or_insert(0.0) += 1.0;
            }
            for tag in &doc.tags {
                *tag_df.entry(tag).or_insert(0.0) += 1.0;
            }
        }
        let term_df: HashMap<String, f64> = term_df
            .into_iter()
            .map(|(t, df)| (t.to_string(), df))
            .collect();
        let tag_df: HashMap<String, f64> = tag_df
            .into_iter()
            .map(|(t, df)| (t.to_string(), df))
            .collect();
        Corpus::with_stats(docs, n, &term_df, &tag_df)
    }

    /// Vectors for `docs` against statistics of a corpus of `n` tasks: how many use each term
    /// and each tag. `new` counts them from `docs` themselves.
    fn with_stats(
        docs: Vec<Doc>,
        n: f64,
        term_df: &HashMap<String, f64>,
        tag_df: &HashMap<String, f64>,
    ) -> Self {
        let vectors: Vec<HashMap<String, f64>> = docs
            .iter()
            .map(|d| {
                d.term_counts
                    .iter()
                    .map(|(term, tf)| {
                        let idf = idf(n, term_df.get(term).copied().unwrap_or(1.0));
                        (term.clone(), (1.0 + tf.ln()) * idf)
                    })
                    .collect()
            })
            .collect();
        let norms = vectors
            .iter()
            .map(|v| v.values().map(|w| w * w).sum::<f64>().sqrt())
            .collect();
        // A tag on every task has weight 0, so routing tags like "hq" never link anything.
        let tag_weight = tag_df
            .iter()
            .map(|(t, df)| (t.clone(), ((n + 1.0) / (df + 1.0)).ln()))
            .collect();
        Corpus {
            docs,
            vectors,
            norms,
            tag_weight,
        }
    }

    /// Score and explain one pair, or `None` when there is no shared feature.
    fn compare(&self, i: usize, j: usize) -> Option<(f64, Value)> {
        let (a, b) = (&self.docs[i], &self.docs[j]);
        let mut shared: Vec<(&String, f64)> = self.vectors[i]
            .iter()
            .filter_map(|(t, wa)| self.vectors[j].get(t).map(|wb| (t, wa * wb)))
            .collect();
        let dot: f64 = shared.iter().map(|(_, p)| p).sum();
        let denom = self.norms[i] * self.norms[j];
        let cosine = if denom > 0.0 { dot / denom } else { 0.0 };
        let shared_tags: Vec<&String> = a.tags.intersection(&b.tags).collect();
        let weigh = |tags: &mut dyn Iterator<Item = &String>| -> f64 {
            tags.map(|t| self.tag_weight.get(t).copied().unwrap_or(0.0))
                .sum()
        };
        let union_weight = weigh(&mut a.tags.union(&b.tags));
        let tag_overlap = if union_weight > 0.0 {
            weigh(&mut shared_tags.iter().copied()) / union_weight
        } else {
            0.0
        };
        if cosine <= 0.0 && tag_overlap <= 0.0 {
            return None;
        }
        let same_initiative = a.initiative_id == b.initiative_id;
        let score = WEIGHT_TEXT * cosine
            + WEIGHT_TAGS * tag_overlap
            + if same_initiative {
                WEIGHT_INITIATIVE
            } else {
                0.0
            };
        if score < MIN_SCORE {
            return None;
        }
        shared.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(y.0)));
        let terms: Vec<&String> = shared
            .iter()
            .take(MAX_EVIDENCE_TERMS)
            .map(|(t, _)| *t)
            .collect();
        let evidence = json!({
            "shared_terms": terms,
            "shared_tags": shared_tags,
            "same_initiative": same_initiative,
            "text_similarity": round3(cosine),
            "tag_overlap": round3(tag_overlap),
        });
        Some((score, evidence))
    }
}

/// How much a term used by `df` of `n` tasks says.
fn idf(n: f64, df: f64) -> f64 {
    ((n + 1.0) / (df + 1.0)).ln() + 1.0
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn delete_task_edges(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM task_graph_edges WHERE task_a = ?1 OR task_b = ?1",
        params![id],
    )?;
    Ok(())
}

/// Which tasks use each term and each tag, so a task is only scored against the tasks it shares
/// something with. Scoring every pair made a first index of a few thousand tasks take minutes.
struct Postings {
    /// Term to (doc, weight) pairs, the weights of `Corpus::vectors`.
    terms: HashMap<String, Vec<(u32, f64)>>,
    /// Tag with a positive weight to the docs that carry it.
    tags: HashMap<String, Vec<u32>>,
    /// The summed tag weight of each doc.
    tag_total: Vec<f64>,
}

impl Postings {
    fn new(corpus: &Corpus) -> Self {
        let mut terms: HashMap<String, Vec<(u32, f64)>> = HashMap::new();
        let mut tags: HashMap<String, Vec<u32>> = HashMap::new();
        let mut tag_total = Vec::with_capacity(corpus.docs.len());
        for (i, doc) in corpus.docs.iter().enumerate() {
            for (term, weight) in &corpus.vectors[i] {
                terms
                    .entry(term.clone())
                    .or_default()
                    .push((i as u32, *weight));
            }
            let mut total = 0.0;
            for tag in &doc.tags {
                let weight = corpus.tag_weight.get(tag).copied().unwrap_or(0.0);
                total += weight;
                if weight > 0.0 {
                    tags.entry(tag.clone()).or_default().push(i as u32);
                }
            }
            tag_total.push(total);
        }
        Postings {
            terms,
            tags,
            tag_total,
        }
    }
}

/// Buffers one pass reuses for every task, so scoring a task costs what it shares, not the corpus.
struct Scratch {
    dot: Vec<f64>,
    shared_tag: Vec<f64>,
    touched: Vec<bool>,
    list: Vec<u32>,
}

impl Scratch {
    fn new(n: usize) -> Self {
        Scratch {
            dot: vec![0.0; n],
            shared_tag: vec![0.0; n],
            touched: vec![false; n],
            list: Vec::new(),
        }
    }

    fn touch(&mut self, j: u32) {
        if !self.touched[j as usize] {
            self.touched[j as usize] = true;
            self.list.push(j);
        }
    }

    fn clear(&mut self) {
        for j in self.list.drain(..) {
            let j = j as usize;
            self.dot[j] = 0.0;
            self.shared_tag[j] = 0.0;
            self.touched[j] = false;
        }
    }
}

/// The best neighbours of doc `i`, best first, at most `MAX_EDGES_PER_TASK`, with their evidence.
/// Same scores as comparing `i` with every other doc, found by walking the postings of its terms
/// and tags. A neighbour is first picked by a score from the postings, then scored and explained
/// by `Corpus::compare`, so what is stored is exactly what that function says.
fn neighbours(
    corpus: &Corpus,
    postings: &Postings,
    scratch: &mut Scratch,
    i: usize,
) -> Vec<(usize, f64, Value)> {
    scratch.clear();
    let me = &corpus.docs[i];
    for (term, weight) in &corpus.vectors[i] {
        if let Some(list) = postings.terms.get(term) {
            for (j, other) in list {
                if *j as usize != i {
                    scratch.touch(*j);
                    scratch.dot[*j as usize] += weight * other;
                }
            }
        }
    }
    for tag in &me.tags {
        let weight = corpus.tag_weight.get(tag).copied().unwrap_or(0.0);
        if weight <= 0.0 {
            continue;
        }
        if let Some(list) = postings.tags.get(tag) {
            for j in list {
                if *j as usize != i {
                    scratch.touch(*j);
                    scratch.shared_tag[*j as usize] += weight;
                }
            }
        }
    }
    let mut likely: Vec<(usize, f64)> = Vec::new();
    for j in scratch.list.iter().map(|j| *j as usize) {
        let denom = corpus.norms[i] * corpus.norms[j];
        let cosine = if denom > 0.0 {
            scratch.dot[j] / denom
        } else {
            0.0
        };
        let union = postings.tag_total[i] + postings.tag_total[j] - scratch.shared_tag[j];
        let overlap = if union > 0.0 {
            scratch.shared_tag[j] / union
        } else {
            0.0
        };
        let initiative = if corpus.docs[j].initiative_id == me.initiative_id {
            WEIGHT_INITIATIVE
        } else {
            0.0
        };
        // A hair under the threshold so float order never drops a pair `compare` would keep.
        let score = WEIGHT_TEXT * cosine + WEIGHT_TAGS * overlap + initiative;
        if score >= MIN_SCORE - SCORE_SLACK {
            likely.push((j, score));
        }
    }
    scratch.clear();
    // Only the best few are explained: a task written from a template is a little like thousands of
    // others, and explaining each of them took minutes. All that tie with the last place stay in.
    if likely.len() > MAX_EDGES_PER_TASK {
        likely.sort_by(|a, b| b.1.total_cmp(&a.1));
        let last = likely[MAX_EDGES_PER_TASK - 1].1;
        likely.retain(|(_, score)| *score >= last - 2.0 * SCORE_SLACK);
    }
    let mut scored: Vec<(usize, f64, Value)> = likely
        .into_iter()
        .filter_map(|(j, _)| {
            let (score, evidence) = corpus.compare(i, j)?;
            Some((j, score, evidence))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then(corpus.docs[a.0].id.cmp(&corpus.docs[b.0].id))
    });
    scored.truncate(MAX_EDGES_PER_TASK);
    scored
}

/// What one pass over the index will write: the tasks to drop, and for each task to re-derive its
/// neighbours and the fingerprint they were derived from.
/// A task to write: its id, the fingerprint it was derived from, and its neighbours with score and evidence.
type Derived = (String, String, Vec<(String, f64, Value)>);

struct Plan {
    gone: Vec<String>,
    indexed: Vec<Derived>,
}

/// The tasks that are live, those the index holds, and what differs. Read only.
struct Snapshot {
    rows: Vec<Row>,
    gone: Vec<String>,
    stale: Vec<usize>,
}

fn read_snapshot(conn: &Connection) -> Result<Snapshot> {
    // One read transaction, so the rows and the index describe the same moment. Never committed:
    // it takes no write lock and there is nothing to commit.
    let tx = conn.unchecked_transaction()?;
    let rows = load_rows(&tx)?;
    let mut indexed: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = tx.prepare("SELECT task_id, fingerprint FROM task_graph_nodes")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (id, fp) = row?;
            indexed.insert(id, fp);
        }
    }
    let live: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let mut gone: Vec<String> = indexed
        .keys()
        .filter(|id| !live.contains(id.as_str()))
        .cloned()
        .collect();
    gone.sort();
    let stale = (0..rows.len())
        .filter(|i| indexed.get(&rows[*i].id) != Some(&rows[*i].fingerprint))
        .collect();
    Ok(Snapshot { rows, gone, stale })
}

/// Derives the neighbours of the stale tasks `todo` (indexes into the snapshot's rows). Takes
/// no lock and writes nothing, so however long it runs, nobody waits for it.
fn derive(corpus: &Corpus, postings: &Postings, todo: &[usize]) -> Vec<Derived> {
    let mut scratch = Scratch::new(corpus.docs.len());
    todo.iter()
        .map(|i| {
            let edges = neighbours(corpus, postings, &mut scratch, *i)
                .into_iter()
                .map(|(j, score, evidence)| (corpus.docs[j].id.clone(), score, evidence))
                .collect();
            (
                corpus.docs[*i].id.clone(),
                corpus.docs[*i].fingerprint.clone(),
                edges,
            )
        })
        .collect()
}

/// Writes a plan in one short write transaction. It waits for its turn (`BEGIN IMMEDIATE`)
/// instead of failing with "database is locked" when another writer committed since the
/// snapshot, which is what the first version of this did under load. A task archived since the
/// snapshot is skipped, and a task edited since is simply stale again next time.
fn apply(conn: &Connection, plan: &Plan) -> Result<()> {
    crate::write_tx::atomically(conn, "task_graph_apply", || -> Result<()> {
        for gone in &plan.gone {
            delete_task_edges(conn, gone)?;
            conn.execute(
                "DELETE FROM task_graph_nodes WHERE task_id = ?1",
                params![gone],
            )?;
        }
        let mut alive = conn
            .prepare("SELECT 1 FROM tasks WHERE id = ?1 AND archived_at IS NULL")
            .map_err(anyhow::Error::from)?;
        let mut is_alive = |id: &str| -> Result<bool> { Ok(alive.exists(params![id])?) };
        for (id, fingerprint, edges) in &plan.indexed {
            if !is_alive(id)? {
                continue;
            }
            delete_task_edges(conn, id)?;
            for (other, score, evidence) in edges {
                if !is_alive(other)? {
                    continue;
                }
                let (lo, hi) = if id < other { (id, other) } else { (other, id) };
                conn.execute(
                    "INSERT OR REPLACE INTO task_graph_edges (task_a, task_b, score, evidence) VALUES (?1, ?2, ?3, ?4)",
                    params![lo, hi, score, evidence.to_string()],
                )?;
            }
            conn.execute(
                "INSERT INTO task_graph_nodes (task_id, fingerprint) VALUES (?1, ?2)
                 ON CONFLICT(task_id) DO UPDATE SET fingerprint = ?2, indexed_at = datetime('now')",
                params![id, fingerprint],
            )?;
        }
        Ok(())
    })
}

/// Brings the index up to date: prunes deleted tasks, re-derives the tasks whose text, tags or
/// initiative changed. Scores of untouched pairs keep the corpus statistics they were computed
/// with until `rebuild`.
///
/// When nothing is stale this reads and returns: no tokenizing, no write lock. Otherwise it
/// derives everything with no lock held and writes `budget` tasks at a time, each batch in its
/// own short write transaction, so a first index of thousands of tasks never keeps other writers
/// waiting. A single budgeted pass used to leave 167 of 367 tasks unindexed and inferred links
/// empty, so this keeps going until nothing is left stale (at most `MAX_SYNC_ROUNDS` batches).
pub fn sync_to_current(conn: &Connection, budget: usize) -> Result<SyncReport> {
    run(conn, budget, MAX_SYNC_ROUNDS)
}

/// One batch of at most `budget` tasks. `stale_remaining` says how many are left.
pub fn sync(conn: &Connection, budget: usize) -> Result<SyncReport> {
    run(conn, budget, 1)
}

fn run(conn: &Connection, budget: usize, rounds: usize) -> Result<SyncReport> {
    let snapshot = read_snapshot(conn)?;
    let mut report = SyncReport {
        tasks: snapshot.rows.len(),
        removed: snapshot.gone.len(),
        stale_remaining: snapshot.stale.len(),
        ..Default::default()
    };
    if snapshot.gone.is_empty() && snapshot.stale.is_empty() {
        return Ok(report);
    }
    let budget = budget.max(1);
    let corpus = if snapshot.stale.is_empty() {
        None
    } else {
        let corpus = Corpus::new(snapshot.rows.into_iter().map(doc_from_row).collect());
        let postings = Postings::new(&corpus);
        Some((corpus, postings))
    };
    let mut gone = snapshot.gone;
    let mut stale = snapshot.stale;
    for _ in 0..rounds.max(1) {
        let take = stale.len().min(budget);
        let todo: Vec<usize> = stale.drain(..take).collect();
        let indexed = match &corpus {
            Some((corpus, postings)) => derive(corpus, postings, &todo),
            None => Vec::new(),
        };
        report.reindexed += indexed.len();
        apply(
            conn,
            &Plan {
                gone: std::mem::take(&mut gone),
                indexed,
            },
        )?;
        report.stale_remaining = stale.len();
        if stale.is_empty() {
            break;
        }
    }
    Ok(report)
}

/// Drops the whole index and re-derives it with fresh corpus statistics.
pub fn rebuild(conn: &Connection) -> Result<SyncReport> {
    crate::write_tx::atomically(conn, "task_graph_drop", || -> Result<()> {
        conn.execute_batch("DELETE FROM task_graph_edges; DELETE FROM task_graph_nodes;")?;
        Ok(())
    })?;
    sync_to_current(conn, DEFAULT_SYNC_BUDGET)
}

pub fn resolve_task(conn: &Connection, id_or_display_id: &str) -> Result<Option<String>> {
    let mut stmt = conn.prepare("SELECT id FROM tasks WHERE id = ?1 OR display_id = ?1")?;
    let mut rows = stmt.query(params![id_or_display_id])?;
    Ok(rows.next()?.map(|r| r.get(0)).transpose()?)
}

fn ref_from_row(r: &rusqlite::Row, offset: usize) -> rusqlite::Result<TaskRef> {
    Ok(TaskRef {
        id: r.get(offset)?,
        display_id: r.get(offset + 1)?,
        title: r.get(offset + 2)?,
        status: r.get(offset + 3)?,
    })
}

const EXPLICIT_SQL: &str = "
    SELECT 'parent', t.id, t.display_id, t.title, t.status FROM tasks c JOIN tasks t ON t.id = c.parent_task_id WHERE c.id = ?1 AND t.archived_at IS NULL
    UNION ALL SELECT 'subtask', t.id, t.display_id, t.title, t.status FROM tasks t WHERE t.parent_task_id = ?1 AND t.archived_at IS NULL
    UNION ALL SELECT 'depends_on', t.id, t.display_id, t.title, t.status FROM task_dependencies d JOIN tasks t ON t.id = d.depends_on_task_id WHERE d.task_id = ?1 AND t.archived_at IS NULL
    UNION ALL SELECT 'dependent', t.id, t.display_id, t.title, t.status FROM task_dependencies d JOIN tasks t ON t.id = d.task_id WHERE d.depends_on_task_id = ?1 AND t.archived_at IS NULL
    LIMIT ?2";

/// Links the user or an agent declared. Read live, so never stale.
pub fn explicit_links(conn: &Connection, task_id: &str) -> Result<Vec<ExplicitLink>> {
    let mut stmt = conn.prepare(EXPLICIT_SQL)?;
    let rows = stmt.query_map(params![task_id, MAX_EXPLICIT as i64], |r| {
        let kind: String = r.get(0)?;
        Ok((kind, ref_from_row(r, 1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (kind, task) = row?;
        let kind = match kind.as_str() {
            KIND_PARENT => KIND_PARENT,
            KIND_SUBTASK => KIND_SUBTASK,
            KIND_DEPENDS_ON => KIND_DEPENDS_ON,
            _ => KIND_DEPENDENT,
        };
        out.push(ExplicitLink { kind, task });
    }
    Ok(out)
}

/// Inferred neighbours of `task_id`, best first, one hop, capped at `limit`.
pub fn inferred_links(conn: &Connection, task_id: &str, limit: usize) -> Result<Vec<InferredLink>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.display_id, t.title, t.status, e.score, e.evidence
         FROM task_graph_edges e
         JOIN tasks t ON t.id = CASE WHEN e.task_a = ?1 THEN e.task_b ELSE e.task_a END
         WHERE e.task_a = ?1 OR e.task_b = ?1
         ORDER BY e.score DESC, t.display_id LIMIT ?2",
    )?;
    let limit = limit.min(MAX_RESULTS) as i64;
    let rows = stmt.query_map(params![task_id, limit], |r| {
        let evidence: String = r.get(5)?;
        Ok(InferredLink {
            task: ref_from_row(r, 0)?,
            score: round3(r.get(4)?),
            evidence: serde_json::from_str(&evidence).unwrap_or(Value::Null),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Same-initiative listing used when the graph has nothing (or fails).
pub fn fallback_listing(conn: &Connection, task_id: &str, limit: usize) -> Result<Vec<TaskRef>> {
    let mut stmt = conn.prepare(
        "SELECT o.id, o.display_id, o.title, o.status FROM tasks t JOIN tasks o
             ON o.initiative_id = t.initiative_id AND o.id <> t.id
         WHERE t.id = ?1 ORDER BY o.updated_at DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![task_id, limit.min(MAX_RESULTS) as i64], |r| {
        ref_from_row(r, 0)
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[cfg(test)]
mod tests;

/// A task like the one being written, with why it is similar.
#[derive(Debug, Clone, Serialize)]
pub struct SimilarTask {
    pub task: TaskRef,
    pub score: f64,
    pub evidence: Value,
}

/// Most tasks, best word match first, that `similar_to_text` reads and scores.
const MAX_SCORED: i64 = 200;
/// Most words of the new text, rarest and most repeated first, used to find those tasks.
const MAX_QUERY_TERMS: usize = 32;

/// How many indexed tasks use each word. Read in one pass: looking words up one at a time costs
/// more than the whole list once there are a few thousand to look up.
fn indexed_usage(conn: &Connection) -> Result<HashMap<String, f64>> {
    let mut stmt = conn.prepare_cached("SELECT term, doc FROM task_fts_vocab")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as f64))
    })?;
    Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
}

/// How many live tasks use `term`, counting `query` itself and not `excluded`.
fn usage(indexed: &HashMap<String, f64>, term: &str, query: &Doc, excluded: Option<&Doc>) -> f64 {
    let mine = f64::from(u8::from(query.term_counts.contains_key(term)));
    let theirs = f64::from(u8::from(
        excluded.is_some_and(|d| d.term_counts.contains_key(term)),
    ));
    indexed.get(term).copied().unwrap_or(0.0) + mine - theirs
}

/// The text of one live task, for scoring.
fn load_doc(conn: &Connection, id: &str) -> Result<Option<Doc>> {
    let mut stmt = conn.prepare_cached(
        "SELECT initiative_id, title, COALESCE(description, '') FROM tasks \
         WHERE id = ?1 AND archived_at IS NULL",
    )?;
    let mut rows = stmt.query(params![id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let (initiative_id, title, description): (String, String, String) =
        (row.get(0)?, row.get(1)?, row.get(2)?);
    let mut tags = conn.prepare_cached("SELECT tag FROM task_tags WHERE task_id = ?1")?;
    let tags = tags
        .query_map(params![id], |r| r.get::<_, String>(0))?
        .map(|t| t.map(|t| t.to_lowercase()))
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    Ok(Some(doc_from_row(Row {
        id: id.to_string(),
        initiative_id,
        title,
        description,
        tags,
        fingerprint: String::new(),
    })))
}

/// The tasks worth scoring against `query`, which is the last doc, with the statistics of every
/// live task. A likely duplicate has to share words (tags and initiative alone score under
/// `DUPLICATE_MIN_SCORE`), so the word index finds it without reading the whole list.
fn candidate_corpus(conn: &Connection, exclude_id: Option<&str>, query: Doc) -> Result<Corpus> {
    let excluded = match exclude_id {
        Some(id) => load_doc(conn, id)?,
        None => None,
    };
    let live: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tasks WHERE archived_at IS NULL",
        [],
        |r| r.get(0),
    )?;
    let n = (live - i64::from(excluded.is_some()) + 1) as f64;

    let indexed = indexed_usage(conn)?;
    let used = |term: &str| usage(&indexed, term, &query, excluded.as_ref());
    let mut weighted: Vec<(&String, f64)> = query
        .term_counts
        .iter()
        // A word only this text has can find nothing.
        .filter(|(term, _)| used(term) > 1.0)
        .map(|(term, tf)| (term, (1.0 + tf.ln()) * idf(n, used(term))))
        .collect();
    weighted.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    // Terms are letters and digits only, so quoting them is enough.
    let wanted = weighted
        .iter()
        .take(MAX_QUERY_TERMS)
        .map(|(term, _)| format!("\"{term}\""))
        .collect::<Vec<_>>()
        .join(" OR ");

    let mut docs = Vec::new();
    if !wanted.is_empty() {
        let ids = conn
            .prepare_cached(
                "SELECT m.task_id FROM task_fts JOIN task_fts_map m ON m.docid = task_fts.rowid \
                 WHERE task_fts MATCH ?1 AND m.task_id <> ?2 \
                 ORDER BY bm25(task_fts, 3.0, 1.0), m.task_id LIMIT ?3",
            )?
            .query_map(
                params![wanted, exclude_id.unwrap_or_default(), MAX_SCORED],
                |r| r.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            docs.extend(load_doc(conn, &id)?);
        }
        // Ties are broken by position, so keep the order the full corpus had.
        docs.sort_by(|a, b| a.id.cmp(&b.id));
    }
    let term_df: HashMap<String, f64> = docs
        .iter()
        .chain([&query])
        .flat_map(|doc| doc.term_counts.keys())
        .map(|term| (term.clone(), used(term)))
        .collect();
    docs.push(query);

    let mut tag_df: HashMap<String, f64> = HashMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT lower(g.tag), COUNT(DISTINCT g.task_id) FROM task_tags g \
           JOIN tasks t ON t.id = g.task_id \
          WHERE t.archived_at IS NULL AND t.id <> ?1 GROUP BY lower(g.tag)",
    )?;
    for row in stmt.query_map(params![exclude_id.unwrap_or_default()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (tag, df) = row?;
        tag_df.insert(tag, df as f64);
    }
    for tag in &docs[docs.len() - 1].tags {
        *tag_df.entry(tag.clone()).or_insert(0.0) += 1.0;
    }
    Ok(Corpus::with_stats(docs, n, &term_df, &tag_df))
}

/// Tasks that read like a task with this title, description, tags and initiative,
/// highest score first. Nothing is written and nothing is indexed: the text is
/// scored against the live tasks the way the stored index would score it, so it
/// works for a task that does not exist yet. `exclude_id` leaves out the task
/// that was just created from this text.
pub fn similar_to_text(
    conn: &Connection,
    exclude_id: Option<&str>,
    initiative_id: &str,
    title: &str,
    description: &str,
    tags: &[String],
) -> Result<Vec<SimilarTask>> {
    let mut term_counts = HashMap::new();
    tokenize(title, TITLE_TERM_BOOST, &mut term_counts);
    tokenize(description, 1.0, &mut term_counts);
    let query = Doc {
        id: String::new(),
        initiative_id: initiative_id.to_string(),
        tags: tags.iter().map(|t| t.to_lowercase()).collect(),
        term_counts,
        fingerprint: String::new(),
    };
    let corpus = candidate_corpus(conn, exclude_id, query)?;
    let new = corpus.docs.len() - 1;
    let mut scored: Vec<(f64, usize, Value)> = (0..new)
        .filter_map(|j| {
            corpus
                .compare(new, j)
                .map(|(score, evidence)| (score, j, evidence))
        })
        .filter(|(score, _, _)| *score >= DUPLICATE_MIN_SCORE)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.truncate(MAX_CANDIDATES);
    let all: Vec<SimilarTask> = scored
        .into_iter()
        .filter_map(|(score, j, evidence)| {
            conn.query_row(
                "SELECT id, display_id, title, status FROM tasks WHERE id = ?1",
                params![&corpus.docs[j].id],
                |r| ref_from_row(r, 0),
            )
            .ok()
            .map(|task| SimilarTask {
                task,
                score: round3(score),
                evidence,
            })
        })
        .collect();
    let (mut open, mut done): (Vec<_>, Vec<_>) =
        all.into_iter().partition(|s| s.task.status != "complete");
    open.truncate(MAX_SIMILAR);
    done.truncate(MAX_SIMILAR);
    open.extend(done);
    open.sort_by(|a, b| b.score.total_cmp(&a.score));
    Ok(open)
}

/// An estimate suggested by how long similar completed tasks took.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EstimateSuggestion {
    pub minutes: i64,
    /// Display ids of the completed tasks it is based on.
    pub based_on: Vec<String>,
}

/// The median leased time of similar completed tasks, rounded to five minutes,
/// when at least `MIN_ESTIMATE_SAMPLES` of them have real leased time. A hint with
/// its evidence, never a value that is written for anyone.
pub fn suggest_estimate(
    conn: &Connection,
    similar: &[SimilarTask],
) -> Result<Option<EstimateSuggestion>> {
    let mut samples: Vec<(i64, String)> = Vec::new();
    for s in similar.iter().filter(|s| s.task.status == "complete") {
        let seconds = crate::tasks::leased_seconds(conn, &s.task.id)?;
        if seconds >= MIN_SAMPLE_SECONDS {
            samples.push((seconds, s.task.display_id.clone()));
        }
    }
    if samples.len() < MIN_ESTIMATE_SAMPLES {
        return Ok(None);
    }
    samples.sort();
    let mid = samples.len() / 2;
    let median = if samples.len().is_multiple_of(2) {
        (samples[mid - 1].0 + samples[mid].0) / 2
    } else {
        samples[mid].0
    };
    let minutes = ((median / 60 + ESTIMATE_ROUNDING_MINUTES / 2) / ESTIMATE_ROUNDING_MINUTES
        * ESTIMATE_ROUNDING_MINUTES)
        .max(ESTIMATE_ROUNDING_MINUTES);
    Ok(Some(EstimateSuggestion {
        minutes,
        based_on: samples.into_iter().map(|(_, id)| id).collect(),
    }))
}
