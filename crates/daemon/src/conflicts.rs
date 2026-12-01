//! Conflicts between an unsent change and the provider's version (FR-033, research R10).
//!
//! Before an update or a delete is sent, the daemon fetches the event. The same etag means
//! nothing changed. A new etag with the same user-visible fields (Graph changes etags on its
//! own) means the change is sent on the new version. Anything else is a conflict that waits
//! for the user; nothing is overwritten or dropped before the user chooses.

use astro_core::model::{Calendar, ChangeOp, Event, PendingChange};

use crate::provider::{Provider, ProviderError, RemoteEvent};

/// What to do with a change after looking at the provider's version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// Send it, based on this etag.
    Send { etag: Option<String> },
    /// The provider has another version (`None`: it was deleted there).
    Conflict { remote: Option<Box<RemoteEvent>> },
    /// A delete of an event the provider deleted too: nothing to send.
    AlreadyDone,
}

/// Compares the provider's current version with the change's base. After a 412 the etag is
/// not trusted (`trust_etag` false) and only the fields count.
pub fn check(
    provider: &dyn Provider,
    token: &str,
    calendar: &Calendar,
    change: &PendingChange,
    event: &Event,
    trust_etag: bool,
) -> Result<Check, ProviderError> {
    let unchecked = Check::Send {
        etag: change.base_etag.clone(),
    };
    // A new event has no other version; an answer to an invitation never conflicts.
    if matches!(change.op, ChangeOp::Create | ChangeOp::Respond) {
        return Ok(unchecked);
    }
    let (Some(base), Some(remote_id)) = (change.base(), event.remote_id.as_deref()) else {
        return Ok(unchecked);
    };
    let Some(remote) = provider.get_event(token, calendar, remote_id)? else {
        return Ok(if change.op == ChangeOp::Delete {
            Check::AlreadyDone
        } else {
            Check::Conflict { remote: None }
        });
    };
    if trust_etag && remote.event.etag.is_some() && remote.event.etag == change.base_etag {
        return Ok(unchecked);
    }
    if base.same_visible_fields(&remote.snapshot()) {
        return Ok(Check::Send {
            etag: remote.event.etag.clone(),
        });
    }
    Ok(Check::Conflict {
        remote: Some(Box::new(remote)),
    })
}
