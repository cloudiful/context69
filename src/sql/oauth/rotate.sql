WITH used AS (
    INSERT INTO context69.oauth_used_refresh(grant_id, digest)
    SELECT id, refresh_hash FROM context69.oauth_grants WHERE id = $1 AND refresh_hash IS NOT NULL
)
UPDATE context69.oauth_grants SET code_hash = NULL, access_hash = $2, refresh_hash = $3,
    scopes = $4, access_until = now() + interval '15 minutes',
    expires_at = CASE WHEN code_hash IS NULL THEN expires_at ELSE now() + interval '30 days' END
WHERE id = $1 AND EXISTS (SELECT 1 FROM context69.users WHERE id = user_id AND disabled_at IS NULL)
RETURNING LEAST(900, floor(extract(epoch FROM expires_at - now()))::integer) AS "ttl!"
