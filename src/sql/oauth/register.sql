WITH expired AS (DELETE FROM context69.oauth_clients WHERE expires_at <= now())
INSERT INTO context69.oauth_clients(client_id, client_name, redirect_uris, expires_at)
SELECT $1, $2, $3, now() + interval '90 days'
WHERE (SELECT count(*) FROM context69.oauth_clients WHERE expires_at > now()) < 10000
