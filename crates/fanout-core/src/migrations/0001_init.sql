-- Fanout schema v1. No column stores a secret: secrets live in the OS keychain,
-- and columns ending in _ref only name a keychain entry.

CREATE TABLE client_credential (
    id             TEXT PRIMARY KEY NOT NULL,
    platform       TEXT NOT NULL CHECK (platform IN ('bluesky','mastodon','youtube','facebook_page','instagram','tiktok','linkedin','x')),
    client_id      TEXT NOT NULL CHECK (length(client_id) BETWEEN 1 AND 512),
    secret_ref     TEXT,
    redirect_mode  TEXT NOT NULL CHECK (redirect_mode IN ('random','fixed','none')),
    redirect_port  INTEGER CHECK (redirect_port IS NULL OR redirect_port BETWEEN 1024 AND 65535),
    instance_url   TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL,
    CHECK ((redirect_mode = 'fixed') = (redirect_port IS NOT NULL))
);
-- One developer app per platform (per instance for Mastodon).
CREATE UNIQUE INDEX ux_client_credential_platform ON client_credential (platform, COALESCE(instance_url, ''));

CREATE TABLE connected_account (
    id                  TEXT PRIMARY KEY NOT NULL,
    platform            TEXT NOT NULL CHECK (platform IN ('bluesky','mastodon','youtube','facebook_page','instagram','tiktok','linkedin','x')),
    credential_id       TEXT REFERENCES client_credential (id) ON DELETE RESTRICT,
    remote_account_id   TEXT NOT NULL,
    handle              TEXT NOT NULL,
    display_name        TEXT,
    avatar_path         TEXT,
    server_url          TEXT,
    scopes_granted      TEXT NOT NULL DEFAULT '',
    token_ref           TEXT,
    access_expires_at   TEXT,
    refresh_expires_at  TEXT,
    status              TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','needs_reauth','disconnected')),
    live_limits_json    TEXT,
    live_limits_at      TEXT,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    UNIQUE (platform, remote_account_id)
);

CREATE TABLE video (
    id                  TEXT PRIMARY KEY NOT NULL,
    source_path         TEXT NOT NULL,
    source_sha256       TEXT,
    size_bytes          INTEGER NOT NULL CHECK (size_bytes >= 0),
    duration_ms         INTEGER,
    width               INTEGER,
    height              INTEGER,
    rotation            INTEGER NOT NULL DEFAULT 0,
    fps                 REAL,
    vcodec              TEXT,
    acodec              TEXT,
    title               TEXT NOT NULL DEFAULT '',
    description         TEXT NOT NULL DEFAULT '',
    hashtags_json       TEXT NOT NULL DEFAULT '[]',
    thumbnail_path      TEXT,
    thumbnail_frame_ms  INTEGER,
    state               TEXT NOT NULL DEFAULT 'draft' CHECK (state IN ('draft','ready','archived')),
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);

CREATE TABLE rendition (
    id           TEXT PRIMARY KEY NOT NULL,
    video_id     TEXT NOT NULL REFERENCES video (id) ON DELETE CASCADE,
    spec_hash    TEXT NOT NULL,
    spec_json    TEXT NOT NULL,
    path         TEXT,
    size_bytes   INTEGER,
    duration_ms  INTEGER,
    status       TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','rendering','ready','failed')),
    passthrough  INTEGER NOT NULL DEFAULT 0 CHECK (passthrough IN (0,1)),
    error        TEXT,
    created_at   TEXT NOT NULL,
    UNIQUE (video_id, spec_hash)
);

CREATE TABLE publish_job (
    id                      TEXT PRIMARY KEY NOT NULL,
    batch_id                TEXT NOT NULL,
    video_id                TEXT NOT NULL REFERENCES video (id) ON DELETE CASCADE,
    account_id              TEXT NOT NULL REFERENCES connected_account (id) ON DELETE CASCADE,
    platform                TEXT NOT NULL,
    rendition_id            TEXT REFERENCES rendition (id) ON DELETE SET NULL,
    override_json           TEXT NOT NULL DEFAULT '{}',
    resolved_metadata_json  TEXT NOT NULL DEFAULT '{}',
    status                  TEXT NOT NULL CHECK (status IN ('scheduled','pending','processing','published','limited','failed','needs_reauth','canceled')),
    phase                   TEXT CHECK (phase IS NULL OR phase IN ('transcoding','uploading','remote_processing','publishing')),
    progress_pct            INTEGER CHECK (progress_pct IS NULL OR progress_pct BETWEEN 0 AND 100),
    limitation              TEXT CHECK (limitation IS NULL OR limitation IN ('private_only','draft_inbox','manual')),
    visibility_requested    TEXT,
    visibility_effective    TEXT,
    scheduled_at            TEXT,
    scheduled_tz            TEXT,
    attempt                 INTEGER NOT NULL DEFAULT 0,
    max_attempts            INTEGER NOT NULL DEFAULT 8,
    next_attempt_at         TEXT,
    heartbeat_at            TEXT,
    idempotency_key         TEXT NOT NULL,
    checkpoint_json         TEXT NOT NULL DEFAULT '{}',
    remote_id               TEXT,
    remote_url              TEXT,
    error_code              TEXT,
    error_message           TEXT,
    created_at              TEXT NOT NULL,
    updated_at              TEXT NOT NULL,
    published_at            TEXT,
    UNIQUE (batch_id, video_id, account_id),
    UNIQUE (idempotency_key)
);
CREATE INDEX ix_publish_job_due ON publish_job (status, scheduled_at);
CREATE INDEX ix_publish_job_retry ON publish_job (status, next_attempt_at);

CREATE TABLE job_event (
    id           TEXT PRIMARY KEY NOT NULL,
    job_id       TEXT NOT NULL REFERENCES publish_job (id) ON DELETE CASCADE,
    at           TEXT NOT NULL,
    from_status  TEXT,
    to_status    TEXT NOT NULL,
    phase        TEXT,
    detail       TEXT
);
CREATE INDEX ix_job_event_job ON job_event (job_id, at);

CREATE TABLE quota_ledger (
    credential_id  TEXT NOT NULL REFERENCES client_credential (id) ON DELETE CASCADE,
    bucket         TEXT NOT NULL,
    window_start   TEXT NOT NULL,
    units_used     INTEGER NOT NULL DEFAULT 0 CHECK (units_used >= 0),
    PRIMARY KEY (credential_id, bucket, window_start)
);

CREATE TABLE app_setting (
    key         TEXT PRIMARY KEY NOT NULL,
    value_json  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
