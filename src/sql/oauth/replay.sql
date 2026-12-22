DELETE FROM context69.oauth_grants WHERE id = $1 AND EXISTS (
    SELECT 1 FROM context69.oauth_used_refresh WHERE grant_id = $1 AND digest = $2
)
