-- NULL 表示无查询，空字符串保留 URL 末尾的问号。
ALTER TABLE bookmarks ADD COLUMN document_query TEXT;
