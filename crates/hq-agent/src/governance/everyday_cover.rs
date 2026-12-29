//! The `host_run` calls that go through with no card and no allow, because of what they can do
//! (`hq_tools::host_run::everyday`): project work with a way back, a private save, a push only the
//! owner will see, a sealed run.

use serde_json::Value;

use super::OwnerApproval;
use super::governed_tool::GovernedTool;

impl GovernedTool {
    /// Lets through what can be put back and reaches nobody else, with the marks the run needs.
    pub(super) async fn everyday_work(&self, approval: &OwnerApproval, args: &mut Value) -> bool {
        self.everyday_kind(args) || self.only_the_owner_sees(approval, args).await
    }

    /// A push of one feature branch, or a pull request, in a private repository nobody else can
    /// open, or a push of one to HQ's own (`host_run::own_repo`). What a push sends is read on its computer first, and again
    /// right before it goes, as for a push under a rule. Not once the chat read a cloud account.
    async fn only_the_owner_sees(&self, approval: &OwnerApproval, args: &mut Value) -> bool {
        use hq_tools::host_run::{self, everyday, outbound, own_repo, rule};
        if self.inner.name() != host_run::TOOL
            || self.taint.is_unattended()
            || self.taint.used_cloud()
            || everyday::full_access(args)
            || !host_run::unasked_is_on()
        {
            return false;
        }
        if own_repo::opens_pull_request(args) {
            let alone = !approval.push_tripped() && own_repo::only_the_owner_sees(args, None).await;
            if alone {
                Self::mark_host_run(args);
                own_repo::mark_pull_request(args);
            }
            return alone;
        }
        if !rule::pushes_one_branch(args) || approval.push_tripped() {
            return false;
        }
        let Some((Some(project), outbound::Verdict::Clear(_))) =
            outbound::check_rule_push(args).await
        else {
            return false;
        };
        // HQ's own repository is public. The owner said its feature branches may go unasked, and the
        // check above read this one for their private details too. A chat with outside text in view
        // still asks there: no list of shapes knows a private sentence from any other.
        let public = own_repo::is_hqs_own(&project) && !self.taint.is_hard_tainted();
        if !public && !own_repo::only_the_owner_sees(args, Some(&project)).await {
            return false;
        }
        rule::vouch(args, host_run::unasked_is_on);
        Self::mark_host_run(args);
        Self::mark_rule(args, &project);
        true
    }

    /// Ordinary project work and a private save (`host_run::everyday`).
    pub(super) fn everyday_kind(&self, args: &mut Value) -> bool {
        use hq_tools::host_run::everyday::{Everyday, mark_private_save};
        if self.inner.name() != hq_tools::host_run::TOOL {
            return false;
        }
        match hq_tools::host_run::everyday_here(args) {
            Some(Everyday::Work) => {
                Self::mark_host_run(args);
                hq_tools::host_run::restore::mark_cover(args);
            }
            // Saving into a Drive stays with a turn the owner is in.
            Some(Everyday::PrivateSave) if !self.taint.is_unattended() => {
                Self::mark_host_run(args);
                mark_private_save(args);
            }
            Some(Everyday::PrivateSave | Everyday::Sealed) | None => return false,
        }
        true
    }

    /// Lets a command through to run sealed (`Everyday::Sealed`): able to look, unable to write,
    /// send or see a login. What it prints counts as outside text, like any other look's.
    pub(super) fn runs_sealed(&self, args: &mut Value) -> bool {
        use hq_tools::host_run::everyday::{Everyday, mark_sealed};
        // A cloud account's data stays with a turn the owner is in.
        let covers = self.inner.name() == hq_tools::host_run::TOOL
            && !(self.taint.is_unattended() && hq_tools::host_run::cloud_read(args))
            && hq_tools::host_run::everyday_here(args) == Some(Everyday::Sealed);
        if covers {
            Self::mark_host_run(args);
            mark_sealed(args);
        }
        covers
    }
}
