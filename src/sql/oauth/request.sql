WITH expired AS (DELETE FROM context69.oauth_grants WHERE expires_at <= now())
INSERT INTO context69.oauth_grants(id, client_id, client_name, redirect_uri, resource, challenge, state, scopes)
SELECT $1, $2, $3, $4, $5, $6, $7, $8
WHERE (SELECT count(*) FROM context69.oauth_grants WHERE approved_at IS NULL) < 10000
