-- 独立本地库。书籍移出、文件替换均不影响历史记录。
CREATE TABLE IF NOT EXISTS conversations (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL CHECK(length(title) BETWEEN 1 AND 200),
    content_bytes INTEGER NOT NULL DEFAULT 0 CHECK(content_bytes BETWEEN 0 AND 33554432),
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
-- 与删除同事务写入。ticket 防止另一连接刚提交的新维护任务被旧任务清除。
CREATE TABLE IF NOT EXISTS history_cleanup (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    ticket BLOB NOT NULL,
    vacuum_needed INTEGER NOT NULL CHECK(vacuum_needed IN (0, 1))
) STRICT;
