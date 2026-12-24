//! The Overview's setup checklist: the optional features the installation
//! checks report as not set up, on their way, or set up but not working,
//! each with where to set it up, follow it or repair it.
use piqueld_client::{
    setup::SetupItem,
    system::{CheckState, SystemCheck, SystemChecks},
};

/// An item the checklist shows, with its check's verdict.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SetupTask {
    /// The item.
    pub item: SetupItem,
    /// Its check.
    pub check: SystemCheck,
}

impl SetupTask {
    /// The Settings tab where it is set up.
    #[must_use]
    pub const fn place(&self) -> &'static str {
        match self.item {
            SetupItem::Traffic | SetupItem::Certificates | SetupItem::WebhookHostname => {
                "/dashboard/settings?tab=networking"
            }
            SetupItem::Dns | SetupItem::GithubApp | SetupItem::Builder | SetupItem::Telemetry => {
                "/dashboard/settings?tab=connections"
            }
        }
    }

    /// Where it is followed once set up, and repaired: the page showing what
    /// it waits for or what failed, or where it is set up.
    #[must_use]
    pub const fn status(&self) -> &'static str {
        match self.item {
            SetupItem::Traffic | SetupItem::Certificates => "/dashboard/system",
            _ => self.place(),
        }
    }
}

/// What the checklist shows from one run of the installation checks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SetupChecklist {
    /// Items never set up, which the account may hide.
    pub to_set_up: Vec<SetupTask>,
    /// Items set up and on their way, such as a GitHub App waiting for its
    /// first push since the daemon started, which the account may hide.
    pub in_progress: Vec<SetupTask>,
    /// Items set up but degraded or blocked, which can't be hidden.
    pub to_repair: Vec<SetupTask>,
    /// Items set up and working.
    pub done: usize,
}

impl SetupChecklist {
    /// The checklist of `checks`, leaving out items turned off on purpose,
    /// and those in `hidden` while they are not set up or on their way.
    #[must_use]
    pub fn new(checks: &SystemChecks, hidden: &[SetupItem]) -> Self {
        let mut list = Self::default();
        for check in checks.all() {
            let (Some(item), Some(state)) = (SetupItem::of(check.id), check.state) else {
                continue;
            };
            let tasks = match state {
                CheckState::Ready => {
                    list.done += 1;
                    continue;
                }
                CheckState::Disabled => continue,
                CheckState::Degraded | CheckState::Blocked => &mut list.to_repair,
                CheckState::Unconfigured | CheckState::Pending if hidden.contains(&item) => {
                    continue;
                }
                CheckState::Unconfigured => &mut list.to_set_up,
                CheckState::Pending => &mut list.in_progress,
            };
            tasks.push(SetupTask {
                item,
                check: check.clone(),
            });
        }
        list
    }

    /// Whether nothing is left to show.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.total() == self.done
    }

    /// Whether an item it shows can be hidden.
    #[must_use]
    pub fn hideable(&self) -> bool {
        !(self.to_set_up.is_empty() && self.in_progress.is_empty())
    }

    /// Items that apply: done, on their way, or left to set up or repair.
    #[must_use]
    pub fn total(&self) -> usize {
        self.done + self.in_progress.len() + self.to_set_up.len() + self.to_repair.len()
    }

    /// How far setup got, such as `2 of 5 done, 1 in progress`.
    #[must_use]
    pub fn progress(&self) -> String {
        let done = format!("{} of {} done", self.done, self.total());
        match self.in_progress.len() {
            0 => done,
            count => format!("{done}, {count} in progress"),
        }
    }
}

#[cfg(test)]
mod tests;
