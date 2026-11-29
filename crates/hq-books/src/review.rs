//! The review list and the only two ways a draft becomes confirmed. `confirm_bulk` can never
//! confirm a row marked unsure: it reads the flag from disk under the write lock and has no
//! parameter that could allow one. `confirm_one` is for a row a person is looking at. Neither
//! takes a row back from confirmed; a later change is a correction row.

use crate::error::Error;
use crate::model::{CustomerId, Kind, Row, RowId, Status};
use crate::store::Books;
use chrono::NaiveDate;
use std::collections::{HashMap, HashSet};
use std::fmt;

/// Most ids one `confirm_bulk` call takes.
pub const MAX_BULK: usize = 500;

/// Why `confirm_bulk` left an id alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// Marked unsure: only `confirm_one` takes it.
    Unsure,
    Unknown,
    AlreadyConfirmed,
    /// The same id appeared earlier in the request.
    Duplicate,
    /// A correction whose original is neither confirmed nor confirmed in this call.
    TargetNotConfirmed,
    /// A payment whose agreement is neither confirmed nor confirmed in this call.
    AgreementNotConfirmed,
}

/// One draft as the review list shows it. Holds a customer name: never log it.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftView {
    pub id: RowId,
    pub kind: Kind,
    pub customer: CustomerId,
    pub customer_name: String,
    pub date: NaiveDate,
    pub amount: i64,
    pub against: Option<RowId>,
    pub corrects: Option<RowId>,
    pub unsure: bool,
    pub source: String,
}

impl fmt::Debug for DraftView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftView")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("customer", &self.customer)
            .field("customer_name", &"<redacted>")
            .field("date", &self.date)
            .field("amount", &self.amount)
            .field("against", &self.against)
            .field("corrects", &self.corrects)
            .field("unsure", &self.unsure)
            .field("source", &self.source)
            .finish()
    }
}

/// Drafts only: flagged first, then clear. Each group is oldest date first, then id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewList {
    pub unsure: Vec<DraftView>,
    pub clear: Vec<DraftView>,
}

impl ReviewList {
    pub fn total(&self) -> usize {
        self.unsure.len() + self.clear.len()
    }

    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }
}

/// What `confirm_bulk` did. Every id in the request is in exactly one of the two lists, once per
/// occurrence.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Confirmed {
    /// Ascending id.
    pub confirmed: Vec<RowId>,
    /// In request order.
    pub skipped: Vec<(RowId, Skip)>,
}

/// A change to a draft. `None` leaves a field alone; `against: Some(None)` clears the agreement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftPatch {
    pub date: Option<NaiveDate>,
    pub amount: Option<i64>,
    pub customer: Option<CustomerId>,
    pub against: Option<Option<RowId>>,
    /// Sets or clears the doubt flag.
    pub unsure: Option<bool>,
}

impl Books {
    /// The drafts waiting for the owner. Empty before `init`. It reads the ledger and the customer
    /// notes one after the other without the write lock, so a concurrent `remove_customer` can leave
    /// a name empty on a row that is about to go; it is for display only.
    pub fn review_list(&self) -> Result<ReviewList, Error> {
        let Some(l) = self.load_ledger()? else {
            return Ok(ReviewList::default());
        };
        let names: HashMap<CustomerId, String> = self
            .load_people()?
            .map(|p| p.customers.into_iter().map(|c| (c.id, c.name)).collect())
            .unwrap_or_default();
        let mut list = ReviewList::default();
        for r in l.rows.iter().filter(|r| r.status == Status::Draft) {
            let view = DraftView {
                id: r.id,
                kind: r.kind,
                customer: r.customer,
                customer_name: names.get(&r.customer).cloned().unwrap_or_default(),
                date: r.date,
                amount: r.amount,
                against: r.against,
                corrects: r.corrects,
                unsure: r.unsure,
                source: r.source.clone(),
            };
            if r.unsure {
                list.unsure.push(view);
            } else {
                list.clear.push(view);
            }
        }
        for group in [&mut list.unsure, &mut list.clear] {
            group.sort_by_key(|v| (v.date, v.id));
        }
        Ok(list)
    }

    /// Confirms the listed drafts that are clear and reports every other id with a reason. The
    /// flag is read from disk under the lock, so a row flagged after the list was shown is
    /// skipped. A correction or payment goes through together with the row it points at, in any
    /// id order; one whose original stays a draft is skipped. The final set is validated once and
    /// written once: if that fails nothing changes and the error names a row, never text. One candidate
    /// that overdraws its original (`NegativeResult`) therefore blocks the whole batch: discard or
    /// edit that draft, or leave its id out, and call again.
    pub fn confirm_bulk(&self, ids: &[RowId]) -> Result<Confirmed, Error> {
        if ids.len() > MAX_BULK {
            return Err(Error::TooMany);
        }
        let _g = self.lock(false)?;
        let Some(l) = self.load_ledger()? else {
            let skipped = ids.iter().map(|id| (*id, Skip::Unknown)).collect();
            return Ok(Confirmed {
                confirmed: Vec::new(),
                skipped,
            });
        };
        let by_id: HashMap<RowId, &Row> = l.rows.iter().map(|r| (r.id, r)).collect();
        let mut skipped: Vec<(usize, RowId, Skip)> = Vec::new();
        let mut first_at: HashMap<RowId, usize> = HashMap::new();
        let mut wanted: HashSet<RowId> = HashSet::new();
        for (pos, id) in ids.iter().enumerate() {
            if first_at.insert(*id, pos).is_some() {
                skipped.push((pos, *id, Skip::Duplicate));
                continue;
            }
            match by_id.get(id) {
                None => skipped.push((pos, *id, Skip::Unknown)),
                Some(r) if r.status == Status::Confirmed => {
                    skipped.push((pos, *id, Skip::AlreadyConfirmed))
                }
                Some(r) if r.unsure => skipped.push((pos, *id, Skip::Unsure)),
                Some(_) => {
                    wanted.insert(*id);
                }
            }
        }
        // Drop what depends on a row that will not be confirmed, until nothing more drops.
        loop {
            let ready = |dep: RowId| {
                wanted.contains(&dep)
                    || by_id
                        .get(&dep)
                        .is_some_and(|d| d.status == Status::Confirmed)
            };
            let dropped: Vec<(RowId, Skip)> = wanted
                .iter()
                .filter_map(|id| {
                    let r = by_id[id];
                    match (r.corrects, r.against) {
                        (Some(t), _) if !ready(t) => Some((*id, Skip::TargetNotConfirmed)),
                        (_, Some(a)) if !ready(a) => Some((*id, Skip::AgreementNotConfirmed)),
                        _ => None,
                    }
                })
                .collect();
            if dropped.is_empty() {
                break;
            }
            for (id, why) in dropped {
                wanted.remove(&id);
                skipped.push((first_at[&id], id, why));
            }
        }
        skipped.sort_by_key(|(pos, _, _)| *pos);
        let skipped: Vec<(RowId, Skip)> = skipped.into_iter().map(|(_, id, s)| (id, s)).collect();
        if wanted.is_empty() {
            return Ok(Confirmed {
                confirmed: Vec::new(),
                skipped,
            });
        }
        let next: Vec<Row> = l
            .rows
            .iter()
            .cloned()
            .map(|mut r| {
                if wanted.contains(&r.id) {
                    r.status = Status::Confirmed;
                }
                r
            })
            .collect();
        self.commit_rows(l, &next)?;
        let mut confirmed: Vec<RowId> = wanted.into_iter().collect();
        confirmed.sort();
        Ok(Confirmed { confirmed, skipped })
    }

    /// Confirms exactly one draft, flagged or not, because a person is looking at it. A flagged
    /// row has its flag cleared in the same write, since a confirmed row never carries one.
    pub fn confirm_one(&self, id: RowId) -> Result<RowId, Error> {
        let _g = self.lock(false)?;
        let l = self.load_ledger()?.ok_or(Error::UnknownRow(id))?;
        let mut next = l.rows.clone();
        let row = next
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or(Error::UnknownRow(id))?;
        if row.status != Status::Draft {
            return Err(Error::NotDraft(id));
        }
        row.status = Status::Confirmed;
        row.unsure = false;
        self.commit_rows(l, &next)?;
        Ok(id)
    }

    /// Changes a draft. A confirmed row is locked for every field, the flag included: the answer
    /// is `Error::Locked`, and a later change is a correction row. The whole set is validated.
    pub fn edit_draft(&self, id: RowId, patch: DraftPatch) -> Result<Row, Error> {
        let _g = self.lock(false)?;
        let l = self.load_ledger()?.ok_or(Error::UnknownRow(id))?;
        let mut next = l.rows.clone();
        let at = next
            .iter()
            .position(|r| r.id == id)
            .ok_or(Error::UnknownRow(id))?;
        if next[at].status != Status::Draft {
            return Err(Error::Locked(id));
        }
        if let Some(c) = patch.customer {
            let people = self.load_people()?.ok_or(Error::NotInitialised)?;
            if !people.customers.iter().any(|p| p.id == c) {
                return Err(Error::UnknownCustomer(c));
            }
        }
        let row = &mut next[at];
        if let Some(d) = patch.date {
            row.date = d;
        }
        if let Some(a) = patch.amount {
            row.amount = a;
        }
        if let Some(c) = patch.customer {
            row.customer = c;
        }
        if let Some(a) = patch.against {
            row.against = a;
        }
        if let Some(u) = patch.unsure {
            row.unsure = u;
        }
        let edited = next[at].clone();
        self.commit_rows(l, &next)?;
        Ok(edited)
    }
}
