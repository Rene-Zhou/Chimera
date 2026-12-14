-- 版本 8：为排队、哈希前尚不知道 ID 或规范路径的操作提供跨连接的起点。
-- 旧记录默认早于所有新请求，不回填，不调整可见性、清理队列或阅读数据。
-- 每个 (ID, 路径) 只保留最近一次归属变更和最近一次兼容打开，后者不能
-- 抹掉移出再加入的版本。路径只存原生路径字节的 SHA-256，避免保留旧文件名。
-- 事务回滚时序号和记录一同回滚。只读打开版本 1–7 时不会查询此表。
CREATE TABLE library_changes (
    revision INTEGER PRIMARY KEY AUTOINCREMENT,
    book_id TEXT NOT NULL,
    path_hash BLOB NOT NULL,
    shared_open INTEGER NOT NULL CHECK (shared_open IN (0, 1)),
    UNIQUE (book_id, path_hash, shared_open)
) STRICT;

CREATE INDEX library_changes_path ON library_changes (path_hash, revision);
