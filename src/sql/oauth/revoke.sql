DELETE FROM context69.oauth_grants WHERE id = $1 AND client_id = $2 AND (access_hash = $3 OR refresh_hash = $3)
