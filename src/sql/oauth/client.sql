SELECT client_name, redirect_uris FROM context69.oauth_clients
WHERE client_id = $1 AND (expires_at IS NULL OR expires_at > now())
