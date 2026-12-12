// 统一 build.rs 的 ACL 清单与运行时的 handler 清单。
macro_rules! app_commands {
    ($callback:ident) => {
        $callback!(
            pick_book,
            open_book,
            close_session,
            library_list,
            library_add,
            library_remove,
            book_toc,
            book_index,
            search_start,
            search_status,
            bookmarks_list,
            bookmark_add,
            bookmark_remove,
            position_get,
            position_set,
            settings_get,
            settings_merge,
            import_v1,
            open_external,
            resolve_open_book,
            take_open_requests,
            smoke_setup,
            smoke_finish
        )
    };
}
