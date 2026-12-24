-- 密钥及其任何片段都不入库。提供方删除时由外键取消选中。
CREATE TABLE IF NOT EXISTS ai_providers (
    id TEXT PRIMARY KEY NOT NULL,
    revision TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
    name TEXT NOT NULL,
    endpoint TEXT NOT NULL CHECK(endpoint IN ('chat','responses','messages')),
    base_url TEXT NOT NULL,
    model TEXT NOT NULL,
    preset TEXT CHECK(length(CAST(preset AS BLOB)) <= 64)
) STRICT;

CREATE TABLE IF NOT EXISTS ai_settings (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
    active_provider TEXT REFERENCES ai_providers(id) ON DELETE SET NULL,
    confirm_before_send INTEGER NOT NULL DEFAULT 0 CHECK(confirm_before_send IN (0,1))
) STRICT;
INSERT OR IGNORE INTO ai_settings(singleton) VALUES(1);

-- 删除先撤销配置。同一事务登记待删除的账号，不保存凭据。
CREATE TABLE IF NOT EXISTS ai_pending_cleanup (
    account TEXT PRIMARY KEY NOT NULL
) STRICT;
