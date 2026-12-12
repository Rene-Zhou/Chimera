-- 去重凭据独立于书签，避免重试时恢复用户已删除的书签。
CREATE TABLE v1_bookmark_imports (
    book_id TEXT NOT NULL REFERENCES books (id) ON DELETE CASCADE,
    legacy_id TEXT NOT NULL,
    PRIMARY KEY (book_id, legacy_id)
) STRICT;

-- v1 以树索引标识节点，换算先序序号需要已解析的目录树。
CREATE TABLE v1_toc_expansion (
    book_id TEXT PRIMARY KEY NOT NULL REFERENCES books (id) ON DELETE CASCADE,
    node_ids TEXT NOT NULL
) STRICT;
