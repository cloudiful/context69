UPDATE context69.oauth_grants SET approved_at = now(), user_id = $2, code_hash = $3,
    scopes = $4, group_ids = $5, state = NULL, expires_at = now() + interval '90 seconds'
WHERE id = $1
