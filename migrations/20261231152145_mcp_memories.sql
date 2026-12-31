CREATE TABLE context69.mcp_memories (
    id uuid PRIMARY KEY,
    user_id bigint NOT NULL,
    project text NOT NULL,
    kind text NOT NULL,
    content text NOT NULL,
    tags text[] NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    expires_at timestamptz,
    version bigint NOT NULL,
    fingerprint text,
    embedding real[],
    retry_at timestamptz
);

CREATE INDEX mcp_memories_owner ON context69.mcp_memories (user_id, project, updated_at DESC, id);
