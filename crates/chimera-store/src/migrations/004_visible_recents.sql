DROP VIEW recents;

CREATE VIEW recents AS
    SELECT id AS book_id, last_opened_at FROM books
    WHERE last_opened_at IS NOT NULL AND in_library = 1;
