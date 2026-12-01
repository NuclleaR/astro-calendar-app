//! FR-037: a "this and following" or "entire series" change replaces the series in the
//! provider and drops individual changes of the occurrences it covers, so the app warns first.

use crate::model::{ChangeScope, Event, EventKind};
use crate::store::{Result, Store, StoreError};

/// Whether `scope` on `target` would drop a changed occurrence among `members` (the rows of
/// the same series): any other changed occurrence for "entire series", a later one for "this
/// and following".
pub fn needs_confirmation(target: &Event, members: &[Event], scope: ChangeScope) -> bool {
    let Some(series) = target.series_remote_id.as_deref() else {
        return false;
    };
    let position = target.series_position().to_db();
    members.iter().any(|member| {
        member.id != target.id
            && member.kind == EventKind::Exception
            && member.series_remote_id.as_deref() == Some(series)
            && match scope {
                ChangeScope::Series => true,
                ChangeScope::Following => member.series_position().to_db() > position,
                ChangeScope::This | ChangeScope::None => false,
            }
    })
}

impl Store {
    /// FR-037 for a stored event.
    pub fn needs_series_confirmation(&self, event_id: i64, scope: ChangeScope) -> Result<bool> {
        if !matches!(scope, ChangeScope::Following | ChangeScope::Series) {
            return Ok(false);
        }
        let target = self.event(event_id)?.ok_or(StoreError::NotFound("event"))?;
        let Some(series) = target.series_remote_id.as_deref() else {
            return Ok(false);
        };
        let members = self.series_members(target.calendar_id, series)?;
        Ok(needs_confirmation(&target, &members, scope))
    }
}
