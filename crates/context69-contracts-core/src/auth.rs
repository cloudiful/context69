use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The group range a personal access token is limited to.
///
/// `All` follows the owner's current accessible groups. `Groups` names the
/// exact stable group ids the token may use; it never grows implicitly and is
/// still intersected with the owner's current access at request time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TokenGroupScope {
    All,
    Groups { group_ids: Vec<i64> },
}

impl TokenGroupScope {
    /// The restricted group ids, or `None` for the unrestricted mode.
    pub fn restricted_group_ids(&self) -> Option<&[i64]> {
        match self {
            Self::All => None,
            Self::Groups { group_ids } => Some(group_ids),
        }
    }

    /// The explicit ids of the restricted mode, normalized for persistence.
    pub fn normalized_group_ids(&self) -> Option<Vec<i64>> {
        self.restricted_group_ids().map(|ids| {
            let mut ids = ids.to_vec();
            ids.sort_unstable();
            ids.dedup();
            ids
        })
    }

    pub fn is_all(&self) -> bool {
        matches!(self, Self::All)
    }

    /// Whether this range is the exact `Groups` mode rather than `All`.
    pub fn is_restricted(&self) -> bool {
        matches!(self, Self::Groups { .. })
    }

    /// Whether this range names `group_id`.
    pub fn allows(&self, group_id: i64) -> bool {
        match self {
            Self::All => true,
            Self::Groups { group_ids } => group_ids.contains(&group_id),
        }
    }
}

/// How the recorded last-used instant must be interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PersonalAccessTokenLastUsedPrecision {
    /// The instant of the most recent successful authorized use observed since
    /// the token's usage tracking switched to precise timestamps.
    Exact,
    /// Legacy telemetry: the first observation of the last UTC day the token
    /// was used, not an exact last-use instant.
    LegacyDay,
}
