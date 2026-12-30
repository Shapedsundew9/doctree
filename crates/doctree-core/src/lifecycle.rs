//! Item lifecycle state machine and tombstone rules (Spec §3).

use crate::error::DoctreeError;
use crate::model::ItemStatus;

/// Returns the allowed target statuses when transitioning from `from`.
#[must_use]
pub const fn allowed_transitions(from: ItemStatus) -> &'static [ItemStatus] {
    match from {
        ItemStatus::Draft => &[ItemStatus::Proposed, ItemStatus::Retired],
        ItemStatus::Proposed => &[ItemStatus::Active, ItemStatus::Draft, ItemStatus::Retired],
        ItemStatus::Active => &[
            ItemStatus::Deprecated,
            ItemStatus::Split,
            ItemStatus::Merged,
            ItemStatus::Retired,
        ],
        ItemStatus::Deprecated => &[ItemStatus::Retired, ItemStatus::Active],
        ItemStatus::Split | ItemStatus::Merged | ItemStatus::Retired => &[],
    }
}

/// Returns `true` if transitioning from `from` to `to` is permitted by Spec §3.
#[must_use]
pub fn can_transition(from: ItemStatus, to: ItemStatus) -> bool {
    allowed_transitions(from).contains(&to)
}

/// Validates a lifecycle transition, returning [`DoctreeError::InvalidTransition`] if disallowed.
///
/// # Errors
///
/// Returns [`DoctreeError::InvalidTransition`] when `to` is not an allowed
/// successor of `from`.
pub fn validate_transition(from: ItemStatus, to: ItemStatus) -> Result<(), DoctreeError> {
    if can_transition(from, to) {
        Ok(())
    } else {
        Err(DoctreeError::InvalidTransition { from, to })
    }
}

/// Returns `true` if `status` is a terminal tombstone (`split`, `merged`, or `retired`).
#[must_use]
pub const fn is_tombstone(status: ItemStatus) -> bool {
    status.is_tombstone()
}
