SELECT id, client_id, client_name, redirect_uri, resource, scopes, group_ids, approved_at, last_used_at, expires_at
FROM context69.oauth_grants
WHERE expires_at > now() AND resource IN ($3, $4) AND (
    ($1::uuid IS NULL AND user_id = $2 AND approved_at IS NOT NULL)
    OR (id = $1 AND approved_at IS NULL AND (user_id IS NULL OR user_id = $2))
) ORDER BY approved_at DESC
