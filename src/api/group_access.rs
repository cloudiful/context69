use anyhow::Result;

use crate::{
    contracts::MembershipRole, domain::GroupRecord, domain_errors::DomainError,
    services::auth::AuthSession,
};

use super::ApiState;

pub(crate) async fn group_for_user(
    state: &ApiState,
    session: &AuthSession,
    group_path: &str,
) -> Result<GroupRecord> {
    let group = state
        .app
        .namespace
        .get_group_for_user(session.user.id, group_path, None)
        .await?
        .ok_or_else(|| DomainError::not_found("unknown group"))
        .map_err(anyhow::Error::from)?;
    crate::authorization::require_group_allowed(session.token_group_scope.as_ref(), group.id)?;
    Ok(group)
}

/// Decide one true group-role gate with the shared engine.
///
/// The engine receives the actual caller id, the actual group id, the live SQL
/// role and the token group ceiling in one call. The rank comparison is gone,
/// so this is the only permission decision for the gate.
pub(crate) fn require_group_role(
    state: &ApiState,
    session: &AuthSession,
    group: &GroupRecord,
    required: MembershipRole,
) -> Result<()> {
    group_action_allowed(
        &state.app.authorizer,
        session.user.id,
        group,
        required,
        session.token_group_scope.as_ref(),
    )
}

/// Decide one group-role gate against the shared engine.
///
/// The engine receives the actual caller id, the actual group id, the live SQL
/// role and the token group ceiling in one call. The rank comparison is gone,
/// so this is the only permission decision for the gate. It stays separate from
/// [`require_group_role`] so tests can exercise the real engine without an
/// application state.
pub(crate) fn group_action_allowed(
    authorizer: &context69_authz::Context69Authorizer,
    user_id: i64,
    group: &GroupRecord,
    required: MembershipRole,
    token_group_scope: Option<&context69_contracts::TokenGroupScope>,
) -> Result<()> {
    if authorizer.check(
        user_id,
        context69_authz::Operation::Group {
            group_id: group.id,
            required: context69_authz::GroupAction::for_role(required),
            current_role: group.current_role,
            token_scope: token_group_scope,
        },
    ) {
        Ok(())
    } else {
        Err(DomainError::forbidden("insufficient permissions for group").into())
    }
}

pub(crate) fn group_access_error_response(error: anyhow::Error) -> axum::response::Response {
    super::error_mapping::group_access_error_response(error)
}
