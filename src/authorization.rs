//! Request-scoped group authorization for personal access tokens.
//!
//! A restricted token may use only the exact group ids it names, intersected
//! with the owner's current access. Unrestricted tokens and browser sessions
//! keep the historical behavior.

use anyhow::Result;

use crate::contracts::TokenGroupScope;
use crate::domain_errors::DomainError;

/// Whether a request carrying `scope` may use `group_id`.
pub fn group_allowed(scope: Option<&TokenGroupScope>, group_id: i64) -> bool {
    scope.is_none_or(|scope| scope.allows(group_id))
}

/// Refuse a group that the token's group range does not name.
pub fn require_group_allowed(scope: Option<&TokenGroupScope>, group_id: i64) -> Result<()> {
    if group_allowed(scope, group_id) {
        Ok(())
    } else {
        Err(DomainError::forbidden("insufficient permissions for group").into())
    }
}

/// Refuse a global operation that cannot be constrained to a group range.
///
/// A group-restricted token is never allowed to fall back to a global listing,
/// directory, or configuration surface.
pub fn require_unrestricted(scope: Option<&TokenGroupScope>) -> Result<()> {
    match scope {
        None | Some(TokenGroupScope::All) => Ok(()),
        Some(TokenGroupScope::Groups { .. }) => Err(DomainError::forbidden(
            "this endpoint is not available to a group-restricted personal access token",
        )
        .into()),
    }
}
