//! 内置问答的本地配置和历史。只读旧库没有这些表，按未配置、空历史处理。
use super::{
    BookId, Connection, Result, Store, StoreError, check_supported_version, database_error,
};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

/// 独立于通用设置的问答选项。
#[derive(Default, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// 是否允许启动请求。
    pub enabled: bool,
    /// 当前提供方编号。
    pub active_provider: Option<String>,
    /// 发送新原文前询问。
    pub confirm_before_send: bool,
}

/// 提供方公开配置。不含凭据或鉴权头。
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

impl Store {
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
        self.read_agent(|db| {
            db.query_row(
                "SELECT enabled,active_provider,confirm_before_send
                 FROM ai_settings WHERE singleton=1",
                [],
                |row| {
                    Ok(Settings {
                        enabled: row.get(0)?,
                        active_provider: row.get(1)?,
                        confirm_before_send: row.get(2)?,
                    })
                },
            )
            .map_err(database_error)
        })
    }

    /// 保存问答设置。活动编号须对应现有提供方。
    pub fn set_ai_settings(&self, s: &Settings) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE ai_settings SET enabled=?1, active_provider=?2,
                 confirm_before_send=?3 WHERE singleton=1",
                params![s.enabled, s.active_provider, s.confirm_before_send],
            )
            .map_err(database_error)?;
            Ok(())
        })
    }

    /// 按创建顺序读取提供方。
    pub fn ai_providers(&self) -> Result<Vec<Provider>> {
        self.read_agent(|db| {
            let mut statement = db
                .prepare(
                    "SELECT id,name,endpoint,base_url,model,preset
                 FROM ai_providers ORDER BY rowid",
                )
                .map_err(database_error)?;
            statement
                .query_map([], |r| {
                    Ok(Provider {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        endpoint: r.get(2)?,
                        base_url: r.get(3)?,
                        model: r.get(4)?,
                        preset: r.get(5)?,
                    })
                })
                .map_err(database_error)?
                .collect::<rusqlite::Result<_>>()
                .map_err(database_error)
        })
    }

    /// 新建或替换提供方。调用方先处理旧地址的凭据。
    pub fn save_ai_provider(&self, p: &Provider) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT INTO ai_providers(id,name,endpoint,base_url,model,preset)
                 VALUES (?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(id) DO UPDATE SET name=?2,endpoint=?3,
                 base_url=?4,model=?5,preset=?6",
                params![p.id, p.name, p.endpoint, p.base_url, p.model, p.preset],
            )
            .map_err(database_error)?;
            Ok(())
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

    /// 返回最近更新的至多 200 个会话。
    pub fn conversations(&self) -> Result<Vec<Summary>> {
        self.read_agent(|db| {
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
        self.read_agent(|db| {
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
            let mut statement = db
                .prepare("SELECT seq,content FROM messages WHERE conversation=? ORDER BY seq")
                .map_err(database_error)?;
            let messages = statement
                .query_map([id], |r| {
                    Ok(Message {
                        seq: r.get(0)?,
                        content: r.get(1)?,
                    })
                })
                .map_err(database_error)?
                .collect::<rusqlite::Result<_>>()
                .map_err(database_error)?;
            Ok(Some(Conversation { summary, messages }))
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
                    "SELECT 1+coalesce((SELECT max(seq) FROM messages WHERE conversation=?1),0)
                 FROM conversations WHERE id=?1",
                    [id],
                    |r| r.get::<_, i64>(0),
                )
                .optional()
                .map_err(database_error)?;
            let Some(next) = next else {
                return Ok(Append::Missing);
            };
            if next > 500 {
                return Ok(Append::Full);
            }
            tx.execute(
                "INSERT INTO messages(conversation,seq,content) VALUES (?,?,?)",
                params![id, next, content],
            )
            .map_err(database_error)?;
            tx.execute(
                "UPDATE conversations SET updated_at=? WHERE id=?",
                params![now, id],
            )
            .map_err(database_error)?;
            Ok(Append::Saved(next))
        })
    }

    /// 改名，返回会话是否存在。
    pub fn rename_conversation(&self, id: &str, title: &str, now: i64) -> Result<bool> {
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
        self.write(|tx| {
            tx.execute("DELETE FROM conversations WHERE id=?", [id])
                .map(|n| n > 0)
                .map_err(database_error)
        })
    }

    /// 连同消息清空本机问答历史。
    pub fn clear_conversations(&self) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM conversations", [])
                .map(|_| ())
                .map_err(database_error)
        })
    }
}
