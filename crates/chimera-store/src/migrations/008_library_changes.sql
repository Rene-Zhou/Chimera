-- 版本 8：为排队、哈希前尚不知道 ID 或规范路径的操作提供跨连接的起点。
-- 旧记录默认早于所有新请求，不回填，不调整可见性、清理队列或阅读数据。
-- 每个 (ID, 路径) 只保留最近一次归属变更和最近一次兼容打开，后者不能
-- 抹掉移出再加入的版本。路径只存原生路径字节的 SHA-256，避免保留旧文件名。
-- 事务回滚时序号和记录一同回滚。只读打开版本 1–7 时不会查询此表。
CREATE TABLE IF NOT EXISTS library_changes (
    revision INTEGER PRIMARY KEY AUTOINCREMENT,
    book_id TEXT NOT NULL,
    path_hash BLOB NOT NULL,
    shared_open INTEGER NOT NULL CHECK (shared_open IN (0, 1)),
    UNIQUE (book_id, path_hash, shared_open)
) STRICT;

CREATE INDEX IF NOT EXISTS library_changes_path ON library_changes (path_hash, revision);

-- 只记已经核实过的可见 ID，不保存第二份文件名。旧登记和尚未找到的文件
-- 在下次登记前于事务外解析。空 ID 不是合法 BookId，只在新版的 IMMEDIATE
-- 写事务内临时存在，标明本次由 Rust 记录具体的 ID 和路径变更。
CREATE TABLE IF NOT EXISTS library_canonical (
    book_id TEXT PRIMARY KEY NOT NULL
) STRICT;

-- 升级前已建立的写连接不知道版本表，也不能从 SQLite 调用 Rust 的路径解析。
-- 其归属变更共用一条全库屏障（空 ID），避免移出再加入或迁走后漏掉旧路径。
-- 只改最近阅读时间或清理标志不影响归属。触发器和写入同事务回滚。
CREATE TRIGGER IF NOT EXISTS library_legacy_insert AFTER INSERT ON books
WHEN NEW.in_library = 1 AND NOT EXISTS (SELECT 1 FROM library_canonical WHERE book_id = '')
BEGIN
    DELETE FROM library_canonical WHERE book_id = NEW.id;
    INSERT INTO library_changes (book_id, path_hash, shared_open) VALUES ('', X'', 0)
        ON CONFLICT DO UPDATE SET revision = excluded.revision;
END;

CREATE TRIGGER IF NOT EXISTS library_legacy_update AFTER UPDATE OF path, in_library ON books
WHEN (OLD.in_library <> NEW.in_library OR (NEW.in_library = 1 AND OLD.path <> NEW.path))
    AND NOT EXISTS (SELECT 1 FROM library_canonical WHERE book_id = '')
BEGIN
    DELETE FROM library_canonical WHERE book_id = NEW.id;
    INSERT INTO library_changes (book_id, path_hash, shared_open) VALUES ('', X'', 0)
        ON CONFLICT DO UPDATE SET revision = excluded.revision;
END;
