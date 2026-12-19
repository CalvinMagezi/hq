//! The notes a note links to and the notes that link to it, from the wikilink index
//! (`hq_db::note_index::links`). `context_expand` and `context_related` follow these first: a
//! team's notes are not concept pages in the entity graph, so without them a worker's notes lead
//! nowhere. The caller still passes every path through the grant's scope; this only finds them.

use hq_db::Database;
use hq_db::note_index::links;

/// Most notes one expansion returns, so a hub note cannot fill a result.
const MAX_FOUND: usize = 24;

/// One neighbour and why it is one.
pub(super) struct Neighbour {
    pub path: String,
    pub why: String,
}

/// Neighbours of `seeds` out to `hops` links, in both directions, each once and none of the seeds.
/// An unreadable index gives nothing: the graph discovery that runs after it is unaffected.
pub(super) fn neighbours(db: &Database, seeds: &[String], hops: usize) -> Vec<Neighbour> {
    let seeds: Vec<String> = seeds.to_vec();
    db.with_conn(move |conn| {
        let mut seen: Vec<String> = seeds.clone();
        let mut frontier = seeds;
        let mut out: Vec<Neighbour> = Vec::new();
        for hop in 1..=hops.max(1) {
            let mut next = Vec::new();
            for from in &frontier {
                let mut found: Vec<(String, &str)> = Vec::new();
                found.extend(
                    links::outlinks(conn, from)?
                        .into_iter()
                        .map(|p| (p, "links to")),
                );
                found.extend(
                    links::backlinks(conn, from)?
                        .into_iter()
                        .map(|p| (p, "is linked from")),
                );
                for (path, how) in found {
                    if seen.contains(&path) {
                        continue;
                    }
                    seen.push(path.clone());
                    let why = if hop == 1 {
                        format!("{how} {from} (wikilink)")
                    } else {
                        format!("{hop} links away, via {from} (wikilink)")
                    };
                    next.push(path.clone());
                    out.push(Neighbour { path, why });
                    if out.len() >= MAX_FOUND {
                        return Ok(out);
                    }
                }
            }
            frontier = next;
        }
        Ok(out)
    })
    .unwrap_or_default()
}
