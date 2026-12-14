-- 版本 8：为排队、哈希前尚不知道 ID 或规范路径的操作提供跨连接的起点。
-- 旧记录默认早于所有新请求。归属冲突由 Rust 在迁移事务外核对文件内容。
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

-- 可写打开时也检查已经被早期 008 标成规范路径的重复登记。通常只需查这一个标志。
CREATE TABLE IF NOT EXISTS library_recheck (
    pending INTEGER PRIMARY KEY CHECK (pending = 1)
) STRICT;
INSERT OR IGNORE INTO library_recheck VALUES (1);

-- 宿主在读取归属后可能唤醒清理线程，检查队列时无需遍历可见书库。
CREATE INDEX IF NOT EXISTS library_hidden ON books (id) WHERE in_library = 0;

-- 只有核实重复归属时自动隐藏的书才允许凭同批导入的两份内容证据迁回。
-- 此记录独立于索引清理进度，任一方后续移出或改址即失效。
CREATE TABLE IF NOT EXISTS library_displaced (
    book_id TEXT PRIMARY KEY NOT NULL REFERENCES books (id) ON DELETE CASCADE,
    owner_id TEXT NOT NULL REFERENCES books (id) ON DELETE CASCADE
) STRICT;

-- 升级前已建立的写连接不知道版本表，也不能从 SQLite 调用 Rust 的路径解析。
-- 其归属变更共用一条全库屏障（空 ID），避免移出再加入或迁走后漏掉旧路径。
-- 只改最近阅读时间或清理标志不影响归属。触发器和写入同事务回滚。
DROP TRIGGER IF EXISTS library_legacy_insert;
CREATE TRIGGER library_legacy_insert AFTER INSERT ON books
WHEN NEW.in_library = 1 AND NOT EXISTS (SELECT 1 FROM library_canonical WHERE book_id = '')
BEGIN
    DELETE FROM library_canonical WHERE book_id = NEW.id;
    INSERT INTO library_recheck VALUES (1) ON CONFLICT DO NOTHING;
    INSERT INTO library_changes (book_id, path_hash, shared_open) VALUES ('', X'', 0)
        ON CONFLICT DO UPDATE SET revision = excluded.revision;
END;

DROP TRIGGER IF EXISTS library_legacy_update;
CREATE TRIGGER library_legacy_update AFTER UPDATE OF path, in_library ON books
WHEN (OLD.in_library <> NEW.in_library OR (NEW.in_library = 1 AND OLD.path <> NEW.path))
    AND NOT EXISTS (SELECT 1 FROM library_canonical WHERE book_id = '')
BEGIN
    DELETE FROM library_canonical WHERE book_id = NEW.id;
    INSERT INTO library_recheck VALUES (1) ON CONFLICT DO NOTHING;
    INSERT INTO library_changes (book_id, path_hash, shared_open) VALUES ('', X'', 0)
        ON CONFLICT DO UPDATE SET revision = excluded.revision;
END;

CREATE TRIGGER IF NOT EXISTS library_forget_displaced AFTER UPDATE OF path, in_library ON books
WHEN OLD.in_library <> NEW.in_library OR OLD.path <> NEW.path
BEGIN
    DELETE FROM library_displaced WHERE book_id = NEW.id OR owner_id = NEW.id;
END;
