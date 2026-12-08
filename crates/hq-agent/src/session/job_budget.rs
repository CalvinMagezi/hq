//! One spending limit for a coding job, shared by its turn and every child that turn starts.

use std::sync::{Arc, Mutex};

/// Why a job's money ran out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStop {
    Budget,
    Credits,
}

/// The limits a job has right now. They can change while it runs: the owner (or HQ, within the
/// owner's ceiling) raises or lowers them, and the next step is checked against the new ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JobLimits {
    pub budget_usd: f64,
    /// The account's credit counter at which the job must stop.
    pub credit_ceiling: Option<f64>,
}

/// Where a job's spending is kept, so a killed run has already paid for what it used.
pub trait JobLedger: Send + Sync {
    fn add_spend(&self, usd: f64);
    fn stopped(&self, why: JobStop);
    /// The limits as they stand now, or `None` to keep the ones the run started with.
    fn limits(&self) -> Option<JobLimits> {
        None
    }
    /// The budget ran out. A budget HQ manages may be raised one step: the new limit.
    fn extend(&self) -> Option<f64> {
        None
    }
}

pub struct JobBudget {
    spent: Mutex<f64>,
    credit_ceiling: Option<f64>,
    /// The newest reading of the account-wide credit counter.
    credits_used: Mutex<Option<f64>>,
    ledger: Arc<dyn JobLedger>,
}

impl std::fmt::Debug for JobBudget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobBudget")
            .field("spent", &self.spent())
            .field("credit_ceiling", &self.credit_ceiling)
            .finish_non_exhaustive()
    }
}

impl JobBudget {
    /// `spent` is what earlier attempts already used.
    pub fn new(spent: f64, credit_ceiling: Option<f64>, ledger: Arc<dyn JobLedger>) -> Self {
        Self {
            spent: Mutex::new(spent),
            credit_ceiling,
            credits_used: Mutex::new(None),
            ledger,
        }
    }

    pub fn has_credit_ceiling(&self) -> bool {
        self.credit_ceiling.is_some()
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, f64> {
        self.spent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn spent(&self) -> f64 {
        *self.guard()
    }

    pub(super) fn add(&self, usd: f64) {
        *self.guard() += usd;
        self.ledger.add_spend(usd);
    }

    /// The account-wide counter after a step. Other Copilot use moves it too, so this can stop a
    /// job early but cannot let other use push it past its cap.
    pub(super) fn credit_reading(&self, used: f64) {
        *self
            .credits_used
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(used);
    }

    /// Why the job must stop now, recording it for the dispatcher. `budget` is the limit the run
    /// started with; a ledger that knows better (the job's row, changed while it ran) wins.
    pub(super) fn stop_now(&self, budget: Option<f64>) -> Option<JobStop> {
        let live = self.ledger.limits();
        let budget = live.map(|l| l.budget_usd).or(budget);
        let ceiling = live.and_then(|l| l.credit_ceiling).or(self.credit_ceiling);
        let used = *self
            .credits_used
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let why = if ceiling
            .zip(used)
            .is_some_and(|(ceiling, used)| used >= ceiling)
        {
            JobStop::Credits
        } else if budget.is_some_and(|limit| self.spent() >= limit) {
            // A budget HQ manages is raised a step instead of ending the run.
            if self
                .ledger
                .extend()
                .is_some_and(|raised| self.spent() < raised)
            {
                return None;
            }
            JobStop::Budget
        } else {
            return None;
        };
        self.ledger.stopped(why);
        Some(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Book {
        added: Mutex<f64>,
        stops: Mutex<Vec<JobStop>>,
    }

    impl JobLedger for Book {
        fn add_spend(&self, usd: f64) {
            *self.added.lock().unwrap() += usd;
        }
        fn stopped(&self, why: JobStop) {
            self.stops.lock().unwrap().push(why);
        }
    }

    #[test]
    fn earlier_attempts_count_and_each_call_is_written_down() {
        let book = Arc::new(Book::default());
        let job = JobBudget::new(0.40, None, book.clone());
        assert_eq!(job.stop_now(Some(0.50)), None);
        job.add(0.10);
        assert!((*book.added.lock().unwrap() - 0.10).abs() < 1e-9);
        assert_eq!(job.stop_now(Some(0.50)), Some(JobStop::Budget));
        assert_eq!(*book.stops.lock().unwrap(), vec![JobStop::Budget]);
    }

    /// A ledger whose limits the test changes while the "run" goes on.
    struct Live {
        limits: Mutex<JobLimits>,
        room: Mutex<Option<f64>>,
        stops: Mutex<Vec<JobStop>>,
    }

    impl JobLedger for Live {
        fn add_spend(&self, _usd: f64) {}
        fn stopped(&self, why: JobStop) {
            self.stops.lock().unwrap().push(why);
        }
        fn limits(&self) -> Option<JobLimits> {
            Some(*self.limits.lock().unwrap())
        }
        fn extend(&self) -> Option<f64> {
            let raised = self.room.lock().unwrap().take()?;
            self.limits.lock().unwrap().budget_usd = raised;
            Some(raised)
        }
    }

    fn live(budget_usd: f64, room: Option<f64>) -> Arc<Live> {
        Arc::new(Live {
            limits: Mutex::new(JobLimits {
                budget_usd,
                credit_ceiling: None,
            }),
            room: Mutex::new(room),
            stops: Mutex::new(Vec::new()),
        })
    }

    #[test]
    fn a_limit_changed_while_the_job_runs_applies_at_the_next_step() {
        let ledger = live(0.50, None);
        let job = JobBudget::new(0.0, None, ledger.clone());
        job.add(0.40);
        assert_eq!(job.stop_now(Some(0.50)), None);
        // Lowered under what it has spent: it stops, and says why.
        ledger.limits.lock().unwrap().budget_usd = 0.30;
        assert_eq!(job.stop_now(Some(0.50)), Some(JobStop::Budget));
        // Raised again: the same run goes on, with no restart.
        ledger.limits.lock().unwrap().budget_usd = 2.0;
        assert_eq!(job.stop_now(Some(0.50)), None);
        // The limit the run started with (0.50) no longer decides anything.
        job.add(1.0);
        assert_eq!(job.stop_now(Some(0.50)), None);
    }

    #[test]
    fn a_budget_hq_manages_is_raised_instead_of_ending_the_run() {
        let ledger = live(0.50, Some(1.0));
        let job = JobBudget::new(0.60, None, ledger.clone());
        assert_eq!(job.stop_now(Some(0.50)), None, "raised to 1.0 and went on");
        assert!(ledger.stops.lock().unwrap().is_empty());
        job.add(0.5);
        // No more room: the run stops as before.
        assert_eq!(job.stop_now(Some(0.50)), Some(JobStop::Budget));
    }

    #[test]
    fn a_raised_credit_cap_lets_a_stopped_job_go_on() {
        let ledger = live(5.0, None);
        ledger.limits.lock().unwrap().credit_ceiling = Some(150.0);
        let job = JobBudget::new(0.0, Some(150.0), ledger.clone());
        job.credit_reading(151.0);
        assert_eq!(job.stop_now(Some(5.0)), Some(JobStop::Credits));
        ledger.limits.lock().unwrap().credit_ceiling = Some(200.0);
        assert_eq!(job.stop_now(Some(5.0)), None);
    }

    #[test]
    fn the_credit_ceiling_stops_a_job_with_money_left() {
        let job = JobBudget::new(0.0, Some(150.0), Arc::new(Book::default()));
        job.credit_reading(149.0);
        assert_eq!(job.stop_now(Some(5.0)), None);
        job.credit_reading(150.0);
        assert_eq!(job.stop_now(Some(5.0)), Some(JobStop::Credits));
    }
}
