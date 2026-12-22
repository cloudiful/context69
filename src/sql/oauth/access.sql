UPDATE context69.oauth_grants SET last_used_at = now()
WHERE access_hash = $1 AND resource = $2 AND access_until > now() AND expires_at > now()
AND EXISTS (SELECT 1 FROM context69.users WHERE id = user_id AND disabled_at IS NULL)
RETURNING user_id AS "user_id!", scopes, group_ids
