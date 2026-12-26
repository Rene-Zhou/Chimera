//! 内置问答的本地配置和历史。只读旧库没有这些表，按未配置、空历史处理。
use super::{
    BookId, Connection, Result, Store, StoreError, check_supported_version, database_error,
};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// 独立于通用设置的问答选项。
#[derive(Default, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// 是否允许启动请求。
    pub enabled: bool,
    /// 当前提供方编号。
    pub active_provider: Option<String>,
}

/// 提供方公开配置。不含凭据或鉴权头。
#[derive(PartialEq, Eq)]
pub struct Provider {
    /// 本机唯一编号。
    pub id: String,
    /// 显示名称。
    pub name: String,
    /// 固定接口类型。
    pub endpoint: String,
    /// 无查询和用户信息的基础地址。
    pub base_url: String,
    /// 发送时复核的模型名。
    pub model: String,
    /// 界面预设标记。
    pub preset: Option<String>,
}

/// 每个模型单独记忆的思考档位。
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiEffort {
    /// 沿用服务默认行为。
    #[default]
    Default,
    /// 关闭思考。
    Off,
    /// 开启思考。
    On,
    /// 最低。
    Minimal,
    /// 低。
    Low,
    /// 中。
    Medium,
    /// 高。
    High,
    /// 更高。
    Xhigh,
    /// 最高。
    Max,
}

/// 同一提供方下有序、互不重复的模型配置。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiModel {
    /// 服务识别的完整模型 ID。
    pub id: String,
    /// 思考档位。
    #[serde(default)]
    pub effort: AiEffort,
    /// 是否收藏。
    #[serde(default)]
    pub favorite: bool,
}

impl AiModel {
    /// 旧版的单模型是一个完整 ID，不按任何分隔符拆分。
    pub fn single(id: &str) -> Vec<Self> {
        vec![Self {
            id: id.into(),
            ..Default::default()
        }]
    }

    /// 检查规范化后的模型列表及选中项。空列表仅用于尚未选定模型的服务。
    pub fn valid_list(models: &[Self], selected: &str) -> bool {
        if models.is_empty() {
            return selected.is_empty();
        }
        let mut ids = std::collections::HashSet::new();
        models.len() <= 256
            && models.iter().all(|model| {
                let id = model.id.as_str();
                !id.is_empty()
                    && id.trim() == id
                    && id.chars().count() <= 200
                    && !id.chars().any(char::is_control)
                    && ids.insert(id)
            })
            && ids.contains(selected)
    }
}

/// 同一读事务中的提供方、模型列表和版本。
pub struct ProviderSnapshot {
    /// 提供方与选中项。
    pub provider: Provider,
    /// 按配置顺序排列的模型。
    pub models: Vec<AiModel>,
    /// 配置改变时换新，不复用。
    pub revision: String,
}

fn read_providers(db: &Connection, id: Option<&str>) -> Result<Vec<ProviderSnapshot>> {
    // 只读打开 009 时不建表。单项查询用于发送前复核，不加载其他服务的模型。
    let sql = if check_supported_version(db)? >= 10 {
        "SELECT p.id,name,endpoint,base_url,model,preset,revision,m.models
         FROM ai_providers p LEFT JOIN ai_provider_models m ON m.provider=p.id"
    } else {
        "SELECT p.id,name,endpoint,base_url,model,preset,revision,NULL FROM ai_providers p"
    };
    let suffix = if id.is_some() {
        " WHERE p.id=?1"
    } else {
        " ORDER BY p.rowid"
    };
    let mut statement = db
        .prepare(&format!("{sql}{suffix}"))
        .map_err(database_error)?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(id))
        .map_err(database_error)?;
    let mut result = Vec::new();
    while let Some(r) = rows.next().map_err(database_error)? {
        let provider = Provider {
            id: r.get(0).map_err(database_error)?,
            name: r.get(1).map_err(database_error)?,
            endpoint: r.get(2).map_err(database_error)?,
            base_url: r.get(3).map_err(database_error)?,
            model: r.get(4).map_err(database_error)?,
            preset: r.get(5).map_err(database_error)?,
        };
        let models = match r.get::<_, Option<String>>(7).map_err(database_error)? {
            Some(text) => serde_json::from_str(&text)
                .map_err(|_| StoreError::Format("模型列表无效".into()))?,
            None => AiModel::single(&provider.model),
        };
        result.push(ProviderSnapshot {
            provider,
            models,
            revision: r.get(6).map_err(database_error)?,
        });
    }
    Ok(result)
}

fn read_settings(db: &Connection) -> Result<Settings> {
    db.query_row(
        "SELECT enabled,active_provider FROM ai_settings WHERE singleton=1",
        [],
        |row| {
            Ok(Settings {
                enabled: row.get(0)?,
                active_provider: row.get(1)?,
            })
        },
    )
    .map_err(database_error)
}

/// 历史记录中的范围，不授予书籍读取权限。
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Scope {
    /// 单本书。
    Book {
        /// 内容标识。
        book: BookId,
    },
    /// 整个可见书库。
    Library,
}

/// 会话列表项。时间为 Unix 秒。
#[derive(Serialize)]
pub struct Summary {
    /// 本机唯一编号。
    pub id: String,
    /// 用户可修改的标题。
    pub title: String,
    /// 创建时的范围。
    pub scope: Scope,
    /// 创建时间。
    pub created_at: i64,
    /// 最近改名或追加时间。
    pub updated_at: i64,
}

/// 前端负责解释内容。
#[derive(Serialize)]
pub struct Message {
    /// 从 1 开始的会话内序号。
    pub seq: i64,
    /// 原样保存的消息 JSON。
    pub content: String,
}

/// 会话与有序消息。
#[derive(Serialize)]
pub struct Conversation {
    /// 会话信息。
    pub summary: Summary,
    /// 按序号升序排列。
    pub messages: Vec<Message>,
    /// 传入下一次分页读取的排他上界，已读到首条时为空。
    pub next_before: Option<i64>,
}

/// 追加消息的业务结果。
#[derive(Debug, PartialEq, Eq)]
pub enum Append {
    /// 成功及新序号。
    Saved(i64),
    /// 会话不存在。
    Missing,
    /// 消息过大或会话已满。
    Full,
}

fn summary(row: &Row<'_>) -> Result<Summary> {
    Ok(Summary {
        id: row.get(0).map_err(database_error)?,
        title: row.get(1).map_err(database_error)?,
        scope: serde_json::from_str(&row.get::<_, String>(2).map_err(database_error)?)
            .map_err(|_| StoreError::Format("会话范围无效".into()))?,
        created_at: row.get(3).map_err(database_error)?,
        updated_at: row.get(4).map_err(database_error)?,
    })
}

/// 会话标题按 Unicode 标量计，拒绝空白和 NUL。
pub fn valid_title(title: &str) -> bool {
    !title.trim().is_empty() && !title.contains('\0') && title.chars().count() <= 200
}

impl Store {
    /// 仅在已排除备份的本地目录打开问答历史数据库，不创建书库表。
    pub fn open_history(path: &std::path::Path) -> Result<Self> {
        let mut db = Connection::open(path).map_err(database_error)?;
        let version: u32 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(database_error)?;
        if version > 1 {
            return Err(StoreError::Database("不支持的历史库版本".into()));
        }
        db.pragma_update(None, "secure_delete", true)
            .map_err(database_error)?;
        db.pragma_update(None, "foreign_keys", true)
            .map_err(database_error)?;
        db.pragma_update(None, "journal_mode", "WAL")
            .map_err(database_error)?;
        db.pragma_update(None, "temp_store", "MEMORY")
            .map_err(database_error)?;
        if version == 0
            || !db
                .table_exists(None, "history_cleanup")
                .map_err(database_error)?
        {
            let tx = db.transaction().map_err(database_error)?;
            tx.execute_batch(include_str!("migrations/history.sql"))
                .map_err(database_error)?;
            tx.pragma_update(None, "user_version", 1)
                .map_err(database_error)?;
            tx.commit().map_err(database_error)?;
        }
        let pending: bool = db
            .query_row("SELECT EXISTS (SELECT 1 FROM history_cleanup)", [], |row| {
                row.get(0)
            })
            .map_err(database_error)?;
        let store = Self {
            connection: Some(std::sync::Mutex::new(db).into()),
            history_cleanup: Default::default(),
            read_only: false,
        };
        if pending {
            // 打开只探测一行。残留页回收交给后台，避免阻塞启动。
            store.sanitize_history(false);
        }
        Ok(store)
    }

    fn read_history<T: Default>(&self, query: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.read(|db| {
            if !db
                .table_exists(None, "conversations")
                .map_err(database_error)?
            {
                return Ok(T::default());
            }
            let tx = db.unchecked_transaction().map_err(database_error)?;
            query(&tx)
        })
    }

    fn read_agent<T: Default>(&self, query: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.read(|db| {
            if check_supported_version(db)? < 9 {
                return Ok(T::default());
            }
            let tx = db.unchecked_transaction().map_err(database_error)?;
            query(&tx)
        })
    }

    /// 读取问答设置。
    pub fn ai_settings(&self) -> Result<Settings> {
        self.read_agent(read_settings)
    }

    /// 在同一事务中读取设置、提供方及各自的有序模型列表。
    pub fn ai_config_snapshot(&self) -> Result<(Settings, Vec<ProviderSnapshot>)> {
        self.read_agent(|db| Ok((read_settings(db)?, read_providers(db, None)?)))
    }

    /// 按编号读取单个提供方的完整配置。
    pub fn ai_provider_snapshot(&self, id: &str) -> Result<Option<ProviderSnapshot>> {
        self.read_agent(|db| Ok(read_providers(db, Some(id))?.pop()))
    }

    /// 保存问答设置。活动编号须对应现有提供方。
    pub fn set_ai_settings(&self, s: &Settings) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE ai_settings SET enabled=?1, active_provider=?2 WHERE singleton=1",
                params![s.enabled, s.active_provider],
            )
            .map_err(database_error)?;
            Ok(())
        })
    }

    /// 按创建顺序读取提供方。
    pub fn ai_providers(&self) -> Result<Vec<Provider>> {
        Ok(self
            .ai_provider_snapshots()?
            .into_iter()
            .map(|(p, _)| p)
            .collect())
    }

    /// 返回提供方和同一快照中的不可复用版本号。
    pub fn ai_provider_snapshots(&self) -> Result<Vec<(Provider, String)>> {
        self.read_agent(|db| {
            Ok(read_providers(db, None)?
                .into_iter()
                .map(|row| (row.provider, row.revision))
                .collect())
        })
    }

    /// 新建或替换提供方。调用方先处理旧地址的凭据。
    pub fn save_ai_provider(&self, p: &Provider) -> Result<()> {
        self.save_ai_provider_revision(p).map(drop)
    }

    /// 兼容旧的单模型调用，返回提交后的版本。
    pub fn save_ai_provider_revision(&self, p: &Provider) -> Result<String> {
        self.save_ai_provider_models(p, &AiModel::single(&p.model), None, false)?
            .ok_or_else(|| StoreError::Database("提供方版本不符".into()))
    }

    /// 在一个写事务内复核版本、保存配置并按需激活。版本不符或目标已删除时返回 None。
    pub fn save_ai_provider_models(
        &self,
        p: &Provider,
        models: &[AiModel],
        expected: Option<&str>,
        activate: bool,
    ) -> Result<Option<String>> {
        if p.preset
            .as_ref()
            .is_some_and(|v| v.len() > 64 || !v.is_ascii())
            || !AiModel::valid_list(models, &p.model)
            || (activate && models.is_empty())
        {
            return Err(StoreError::Format("提供方配置无效".into()));
        }
        self.write(|tx| {
            let old = read_providers(tx, Some(&p.id))?.pop();
            if let Some(revision) = expected
                && old.as_ref().is_none_or(|row| row.revision != revision)
            {
                return Ok(None);
            }
            if old.is_none()
                && tx
                    .query_row("SELECT count(*)>=50 FROM ai_providers", [], |r| {
                        r.get::<_, bool>(0)
                    })
                    .map_err(database_error)?
            {
                return Err(StoreError::Format("提供方已满".into()));
            }
            let revision =
                if let Some(row) = old.filter(|row| row.provider == *p && row.models == models) {
                    row.revision
                } else {
                    let revision = tx
                        .query_row(
                            "INSERT INTO ai_providers(id,name,endpoint,base_url,model,preset)
                     VALUES (?1,?2,?3,?4,?5,?6)
                     ON CONFLICT(id) DO UPDATE SET name=?2,endpoint=?3,
                     base_url=?4,model=?5,preset=?6,revision=excluded.revision
                     RETURNING revision",
                            params![p.id, p.name, p.endpoint, p.base_url, p.model, p.preset],
                            |row| row.get(0),
                        )
                        .map_err(database_error)?;
                    let encoded = serde_json::to_string(models)
                        .map_err(|_| StoreError::Format("模型列表无效".into()))?;
                    tx.execute(
                        "INSERT INTO ai_provider_models(provider,models) VALUES (?1,?2)
                     ON CONFLICT(provider) DO UPDATE SET models=?2",
                        params![p.id, encoded],
                    )
                    .map_err(database_error)?;
                    revision
                };
            if activate {
                tx.execute(
                    "UPDATE ai_settings SET active_provider=? WHERE singleton=1",
                    [&p.id],
                )
                .map_err(database_error)?;
            }
            Ok(Some(revision))
        })
    }

    /// 删除提供方，同时清除其选中状态。
    pub fn remove_ai_provider(&self, id: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM ai_providers WHERE id=?", [id])
                .map(|_| ())
                .map_err(database_error)
        })
    }

    /// 删除配置并登记待清理账号，进程中断也可重试。
    pub fn retire_ai_provider(&self, id: &str, account: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM ai_providers WHERE id=?", [id])
                .map_err(database_error)?;
            tx.execute(
                "INSERT OR IGNORE INTO ai_pending_cleanup(account) VALUES(?)",
                [account],
            )
            .map_err(database_error)?;
            Ok(())
        })
    }

    /// 返回仍需清理的凭据账号。
    pub fn pending_credentials(&self) -> Result<Vec<String>> {
        self.read_agent(|db| {
            let mut stmt = db
                .prepare("SELECT account FROM ai_pending_cleanup ORDER BY rowid")
                .map_err(database_error)?;
            stmt.query_map([], |r| r.get(0))
                .map_err(database_error)?
                .collect::<rusqlite::Result<_>>()
                .map_err(database_error)
        })
    }

    /// 只有在系统凭据已删除或确认不存在后才移除记录。
    pub fn finish_credential_cleanup(&self, account: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM ai_pending_cleanup WHERE account=?", [account])
                .map(drop)
                .map_err(database_error)
        })
    }

    /// 返回最近更新的至多 200 个会话。
    pub fn conversations(&self) -> Result<Vec<Summary>> {
        self.read_history(|db| {
            let mut statement = db
                .prepare(
                    "SELECT id,title,scope,created_at,updated_at FROM conversations
                 ORDER BY updated_at DESC,rowid DESC LIMIT 200",
                )
                .map_err(database_error)?;
            let mut rows = statement.query([]).map_err(database_error)?;
            let mut list = Vec::new();
            while let Some(row) = rows.next().map_err(database_error)? {
                list.push(summary(row)?);
            }
            Ok(list)
        })
    }

    /// 创建空会话。
    pub fn create_conversation(
        &self,
        id: &str,
        title: &str,
        scope: Scope,
        now: i64,
    ) -> Result<Summary> {
        if !valid_title(title) {
            return Err(StoreError::Format("会话标题无效".into()));
        }
        let encoded =
            serde_json::to_string(&scope).map_err(|_| StoreError::Format("会话范围无效".into()))?;
        self.write(|tx| {
            tx.execute(
                "INSERT INTO conversations(id,title,scope,created_at,updated_at)
                 VALUES (?1,?2,?3,?4,?4)",
                params![id, title, encoded, now],
            )
            .map_err(database_error)?;
            Ok(Summary {
                id: id.to_owned(),
                title: title.to_owned(),
                scope,
                created_at: now,
                updated_at: now,
            })
        })
    }

    /// 在同一快照内读取摘要和消息。
    pub fn conversation(&self, id: &str) -> Result<Option<Conversation>> {
        self.conversation_page(id, None)
    }

    /// 从最新一条或 before 前一条向前分页，至多读取 4 MiB，页内升序。
    pub fn conversation_page(&self, id: &str, before: Option<i64>) -> Result<Option<Conversation>> {
        self.read_history(|db| {
            let mut statement = db
                .prepare(
                    "SELECT id,title,scope,created_at,updated_at FROM conversations WHERE id=?",
                )
                .map_err(database_error)?;
            let mut rows = statement.query([id]).map_err(database_error)?;
            let Some(row) = rows.next().map_err(database_error)? else {
                return Ok(None);
            };
            let summary = summary(row)?;
            let mut statement=db.prepare(
                "SELECT seq,content FROM messages WHERE conversation=? AND seq<? ORDER BY seq DESC"
            ).map_err(database_error)?;
            let mut rows = statement
                .query(params![id, before.unwrap_or(501)])
                .map_err(database_error)?;
            let mut messages = Vec::<Message>::new();
            let mut remaining = 4 * 1024 * 1024;
            let mut next_before = None;
            while let Some(row) = rows.next().map_err(database_error)? {
                let content = row
                    .get_ref(1)
                    .map_err(database_error)?
                    .as_str()
                    .map_err(|_| StoreError::Format("消息格式无效".into()))?;
                if content.len() > remaining {
                    next_before = messages.last().map(|m| m.seq);
                    break;
                }
                remaining -= content.len();
                messages.push(Message {
                    seq: row.get(0).map_err(database_error)?,
                    content: content.into(),
                });
            }
            messages.reverse();
            Ok(Some(Conversation {
                summary,
                messages,
                next_before,
            }))
        })
    }

    /// 在写事务内检查容量、分配序号并更新会话时间。
    pub fn append_message(&self, id: &str, content: &str, now: i64) -> Result<Append> {
        self.write(|tx| {
            if content.len() > 1024 * 1024 {
                return Ok(Append::Full);
            }
            let next = tx
                .query_row(
                    "SELECT 1+coalesce((SELECT max(seq) FROM messages WHERE conversation=?1),0),
                        content_bytes
                 FROM conversations WHERE id=?1",
                    [id],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
                )
                .optional()
                .map_err(database_error)?;
            let Some((next, used)) = next else {
                return Ok(Append::Missing);
            };
            if next > 500 || used > 32 * 1024 * 1024 - content.len() as i64 {
                return Ok(Append::Full);
            }
            tx.execute(
                "INSERT INTO messages(conversation,seq,content) VALUES (?,?,?)",
                params![id, next, content],
            )
            .map_err(database_error)?;
            tx.execute(
                "UPDATE conversations SET updated_at=?,content_bytes=? WHERE id=?",
                params![now, used + content.len() as i64, id],
            )
            .map_err(database_error)?;
            Ok(Append::Saved(next))
        })
    }

    /// 改名，返回会话是否存在。
    pub fn rename_conversation(&self, id: &str, title: &str, now: i64) -> Result<bool> {
        if !valid_title(title) {
            return Err(StoreError::Format("会话标题无效".into()));
        }
        self.write(|tx| {
            tx.execute(
                "UPDATE conversations SET title=?,updated_at=? WHERE id=?",
                params![title, now, id],
            )
            .map(|n| n > 0)
            .map_err(database_error)
        })
    }

    /// 连同消息删除一条会话，返回会话是否存在。
    pub fn remove_conversation(&self, id: &str) -> Result<bool> {
        let removed = self.write(|tx| {
            let removed = tx
                .execute("DELETE FROM conversations WHERE id=?", [id])
                .map_err(database_error)?
                > 0;
            if removed {
                schedule_cleanup(tx, false)?;
            }
            Ok(removed)
        })?;
        if removed {
            self.sanitize_history(true);
        }
        Ok(removed)
    }

    /// 连同消息清空本机问答历史。
    pub fn clear_conversations(&self) -> Result<()> {
        self.clear_conversations_guarded(|| Ok(|| {}))
    }

    /// 在删除已执行、即将提交时取得宿主的撤销锁，提交成功才执行返回的回调。
    /// 回调可持有锁守卫。提交失败时直接释放，提交后维护不持有宿主锁。
    pub fn clear_conversations_guarded<F: FnOnce()>(
        &self,
        before_commit: impl FnOnce() -> Result<F>,
    ) -> Result<()> {
        {
            let mut connection = self.writer()?;
            let tx = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(database_error)?;
            tx.execute("DELETE FROM conversations", [])
                .map_err(database_error)?;
            schedule_cleanup(&tx, true)?;
            let committed = before_commit()?;
            tx.commit().map_err(database_error)?;
            committed();
        }
        self.sanitize_history(true);
        Ok(())
    }

    // 维护失败不能把已提交的删除报告为回滚。持久标记在清理完成前一直有效。
    fn sanitize_history(&self, immediate: bool) {
        let Some(connection) = &self.connection else {
            return;
        };
        let Ok(db) = connection.lock() else { return };
        let cleanup = self.history_cleanup.clone();
        if (immediate && run_cleanup(&db)) || cleanup.retrying.swap(true, Ordering::Relaxed) {
            return;
        }
        let weak = Arc::downgrade(connection);
        // 每个历史库至多一个重试线程。检查与复位均在连接锁内，避免漏掉并发删除。
        if std::thread::Builder::new()
            .name("chimera-history-checkpoint".into())
            .spawn(move || {
                let mut delay = Duration::from_millis(100);
                loop {
                    std::thread::sleep(delay);
                    let Some(connection) = weak.upgrade() else {
                        return;
                    };
                    let Ok(db) = connection.lock() else { return };
                    if run_cleanup(&db) {
                        cleanup.retrying.store(false, Ordering::Relaxed);
                        return;
                    }
                    delay = (delay * 2).min(Duration::from_secs(10));
                }
            })
            .is_err()
        {
            self.history_cleanup
                .retrying
                .store(false, Ordering::Relaxed);
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct HistoryCleanup {
    retrying: AtomicBool,
}

fn schedule_cleanup(db: &Connection, clear: bool) -> Result<()> {
    db.execute(
        "INSERT INTO history_cleanup VALUES(1, randomblob(16), ?1)
         ON CONFLICT(id) DO UPDATE SET ticket=excluded.ticket,
             vacuum_needed=max(vacuum_needed, excluded.vacuum_needed)",
        [clear],
    )
    .map_err(database_error)?;
    Ok(())
}

fn run_cleanup(db: &Connection) -> bool {
    let pending = db
        .query_row(
            "SELECT ticket, vacuum_needed FROM history_cleanup",
            [],
            |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, bool>(1)?)),
        )
        .optional();
    let Ok(pending) = pending else { return false };
    let Some((ticket, vacuum)) = pending else {
        return truncate(db);
    };
    if vacuum {
        if db.execute_batch("VACUUM").is_err() {
            return false;
        }
        // 忙读者只需重试检查点，避免反复重建整个库。
        if !matches!(
            db.execute(
                "UPDATE history_cleanup SET vacuum_needed=0 WHERE ticket=?",
                [&ticket]
            ),
            Ok(1)
        ) {
            return false;
        }
    }
    // 截断成功后才移除任务。最后一次截断仅清理标记自身产生的 WAL。
    truncate(db)
        && matches!(
            db.execute("DELETE FROM history_cleanup WHERE ticket=?", [&ticket]),
            Ok(1)
        )
        && truncate(db)
}

// TRUNCATE 被读事务挡住时，SQL 本身仍可能成功，必须检查结果的第一列。
// 不让检查点占用默认的 5 秒锁等待预算。
fn truncate(db: &Connection) -> bool {
    let Ok(timeout) = db.pragma_query_value(None, "busy_timeout", |row| row.get::<_, i64>(0))
    else {
        return false;
    };
    if db.busy_timeout(Duration::ZERO).is_err() {
        return false;
    }
    let status = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    });
    let _ = db.pragma_update(None, "busy_timeout", timeout);
    matches!(status, Ok(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_vacuum_is_resumed_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        let wal = dir.path().join("history.sqlite-wal");
        let marker = "SYNTHETIC-LEGACY-VACUUM";
        let present = |file: &std::path::Path| {
            std::fs::read(file)
                .unwrap_or_default()
                .windows(marker.len())
                .any(|part| part == marker.as_bytes())
        };
        let store = Store::open_history(&path).unwrap();
        store
            .create_conversation("legacy", marker, Scope::Library, 1)
            .unwrap();
        store
            .append_message("legacy", &marker.repeat(5000), 2)
            .unwrap();
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch(
                "PRAGMA secure_delete=OFF; PRAGMA foreign_keys=ON;
            DELETE FROM conversations; PRAGMA wal_checkpoint(TRUNCATE)",
            )
            .unwrap();
        assert!(present(&path));
        store
            .writer()
            .unwrap()
            .busy_timeout(Duration::ZERO)
            .unwrap();
        // 提交后立即占住写锁，确定性地令第一次 VACUUM 失败。
        store
            .clear_conversations_guarded(|| Ok(|| writer.execute_batch("BEGIN IMMEDIATE").unwrap()))
            .unwrap();
        assert!(store.history_cleanup.retrying.load(Ordering::Relaxed));
        drop(store);
        assert!(present(&path));
        // 即使旧写者仍未离开，打开现有库也无需等待写锁或同步执行维护。
        let reopened = Store::open_history(&path).unwrap();
        writer.execute_batch("ROLLBACK").unwrap();
        drop(writer);
        let until = std::time::Instant::now() + Duration::from_secs(4);
        while present(&path) || present(&wal) {
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(reopened.conversations().unwrap().is_empty());
    }
}
