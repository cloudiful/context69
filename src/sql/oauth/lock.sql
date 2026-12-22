SELECT client_id, redirect_uri, resource, scopes, group_ids, challenge, state, user_id, approved_at,
       code_hash, refresh_hash
FROM context69.oauth_grants WHERE id = $1 AND expires_at > now() FOR UPDATE
