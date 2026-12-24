-- 密钥及其任何片段都不入库。提供方删除时由外键取消选中。
CREATE TABLE IF NOT EXISTS ai_providers (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    endpoint TEXT NOT NULL CHECK(endpoint IN ('chat','responses','messages')),
    base_url TEXT NOT NULL,
    model TEXT NOT NULL,
    preset TEXT
) STRICT;

CREATE TABLE IF NOT EXISTS ai_settings (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
    active_provider TEXT REFERENCES ai_providers(id) ON DELETE SET NULL,
    confirm_before_send INTEGER NOT NULL DEFAULT 0 CHECK(confirm_before_send IN (0,1))
) STRICT;
INSERT OR IGNORE INTO ai_settings(singleton) VALUES(1);

-- 书籍移出、文件替换均不影响历史记录。
CREATE TABLE IF NOT EXISTS conversations (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    scope TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS conversation_time ON conversations(updated_at DESC);
CREATE TABLE IF NOT EXISTS messages (
    conversation TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL CHECK(seq BETWEEN 1 AND 500),
    content TEXT NOT NULL CHECK(length(CAST(content AS BLOB)) <= 1048576),
    PRIMARY KEY(conversation,seq)
) STRICT;
