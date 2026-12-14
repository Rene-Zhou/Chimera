-- 只处理升级后明确发生的移出与替换，旧的隐藏记录可能仅有 CLI 缓存。
ALTER TABLE books ADD COLUMN cleanup_pending INTEGER NOT NULL DEFAULT 0
    CHECK (cleanup_pending IN (0, 1));
