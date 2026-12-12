CREATE TABLE books (
    id TEXT PRIMARY KEY NOT NULL,
    path BLOB NOT NULL,
    title TEXT NOT NULL,
    size BLOB NOT NULL CHECK (length(size) = 8),
    mtime INTEGER NOT NULL,
    added_at INTEGER NOT NULL,
    last_opened_at INTEGER
) STRICT;

CREATE INDEX books_cache ON books (path, size, mtime, last_opened_at DESC);
CREATE INDEX books_recent ON books (last_opened_at DESC, added_at DESC, id);

CREATE VIEW recents AS
    SELECT id AS book_id, last_opened_at FROM books
    WHERE last_opened_at IS NOT NULL;

CREATE TABLE bookmarks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    book_id TEXT NOT NULL REFERENCES books (id) ON DELETE CASCADE,
    locator TEXT NOT NULL,
    title TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX bookmarks_by_book ON bookmarks (book_id, created_at, id);

CREATE TABLE positions (
    book_id TEXT PRIMARY KEY NOT NULL REFERENCES books (id) ON DELETE CASCADE,
    locator TEXT NOT NULL
) STRICT;

CREATE TABLE toc_expansion (
    book_id TEXT PRIMARY KEY NOT NULL REFERENCES books (id) ON DELETE CASCADE,
    expanded TEXT NOT NULL
) STRICT;

CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    data TEXT NOT NULL
) STRICT;
