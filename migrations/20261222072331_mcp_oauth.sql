CREATE TABLE context69.oauth_clients (
    client_id text PRIMARY KEY,
    client_name text NOT NULL,
    redirect_uris text[] NOT NULL,
    expires_at timestamptz
);

CREATE TABLE context69.oauth_grants (
    id uuid PRIMARY KEY,
    client_id text NOT NULL,
    client_name text NOT NULL,
    redirect_uri text NOT NULL,
    resource text NOT NULL,
    challenge text NOT NULL,
    state text,
    scopes text[] NOT NULL,
    group_ids bigint[],
    user_id bigint,
    approved_at timestamptz,
    last_used_at timestamptz,
    code_hash text,
    access_hash text,
    access_until timestamptz,
    refresh_hash text,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '10 minutes'
);
CREATE INDEX oauth_owner ON context69.oauth_grants (user_id, approved_at DESC);
CREATE INDEX oauth_expiry ON context69.oauth_grants (expires_at);
CREATE UNIQUE INDEX oauth_access ON context69.oauth_grants (access_hash) WHERE access_hash IS NOT NULL;
CREATE TABLE context69.oauth_used_refresh (
    digest text PRIMARY KEY,
    grant_id uuid NOT NULL REFERENCES context69.oauth_grants(id) ON DELETE CASCADE
);
