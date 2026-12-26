// 统一 build.rs 的 ACL 清单与运行时的 handler 清单。
macro_rules! production_commands {
    // 发起联网的三个入口在 invoke_handler 同步固定代次，单独分派。
    (handler $(, $extra:ident)*) => {
        production_commands!(@emit handler, [], [$($extra),*])
    };
    ($callback:ident $(, $extra:ident)*) => {
        production_commands!(@emit $callback, [ai_fetch_start], [ai_models_list, ai_model_test $(, $extra)*])
    };
    (@emit $callback:ident, [$($first:ident),*], [$($extra:ident),*]) => {
        $callback!(
            $($first,)*
            desktop_window,
            pick_book,
            open_book,
            close_session,
            fork_session,
            library_list,
            library_add,
            library_remove,
            book_toc,
            book_index,
            alink_lookup,
            search_start,
            search_status,
            search_cancel,
            bookmarks_list,
            bookmark_add,
            bookmark_update,
            bookmark_remove,
            toc_expansion_get,
            toc_expansion_set,
            position_get,
            position_set,
            settings_get,
            settings_merge,
            prepare_external_link,
            open_external_link,
            resolve_open_book,
            resolve_page_target,
            take_open_requests,
            ai_config_get,
            ai_config_set,
            ai_provider_save,
            ai_provider_remove,
            ai_key_set,
            ai_key_clear,
            ai_fetch_poll,
            ai_fetch_cancel,
            agent_search_status,
            agent_grant_open,
            agent_scope_check,
            agent_toc,
            agent_read,
            agent_cite,
            conversations_list,
            conversation_create,
            conversation_get,
            conversation_append,
            conversation_rename,
            conversation_remove,
            conversations_clear
            $(, $extra)*
        )
    };
}

#[cfg(not(feature = "smoke"))]
macro_rules! app_commands {
    ($callback:ident) => { production_commands!($callback) };
}

#[cfg(feature = "smoke")]
macro_rules! app_commands {
    ($callback:ident) => {
        production_commands!($callback, smoke_setup, smoke_finish, smoke_snapshot)
    };
}
