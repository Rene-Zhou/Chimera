//! 存量库和仍在运行的旧版写者可能把不同的原生路径登记给同一文件。
//! 仅在可写打开或旧写者触发复核时汇总归属，普通查询只探测单行标志。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction, params};
use sha2::{Digest, Sha256};

use super::{latest_revision, mark_canonical, record_change, record_id_change};
use crate::{
    Book, BookId, Result, Store, database_error, decode_path, encode_path, format_error, query_ids,
};

pub(super) fn pending(connection: &Connection) -> Result<bool> {
    connection
        .query_row("SELECT EXISTS (SELECT 1 FROM library_recheck)", [], |row| {
            row.get(0)
        })
        .map_err(database_error)
}

#[derive(PartialEq)]
struct Claim {
    id: String,
    raw: Vec<u8>,
    canonical: bool,
}

impl Claim {
    fn resolve(&self) -> Result<Option<PathBuf>> {
        let path = PathBuf::from(decode_path(self.raw.clone())?);
        Ok(if self.canonical {
            Some(path)
        } else {
            path.canonicalize().ok()
        })
    }
}

fn snapshot(connection: &Connection) -> Result<Vec<Claim>> {
    connection
        .prepare(
            "SELECT id, path, book_id IS NOT NULL FROM books
             LEFT JOIN library_canonical ON book_id = id WHERE in_library = 1 ORDER BY id",
        )
        .map_err(database_error)?
        .query_map([], |row| {
            Ok(Claim {
                id: row.get(0)?,
                raw: row.get(1)?,
                canonical: row.get(2)?,
            })
        })
        .map_err(database_error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(database_error)
}

// 元数据只能发现读取中的变化，不能确认身份。失联、非普通文件和不稳定的
// 路径一律保留，不能凭登记时间、大小或字典序选出所有者。
fn content_id(path: &Path) -> io::Result<BookId> {
    if !path.is_file() || path.canonicalize()? != path {
        return Err(io::Error::other("无法核实书籍路径"));
    }
    let file = File::open(path)?;
    let before = file.metadata()?;
    let mut reader = file.take(before.len());
    let mut hash = Sha256::new();
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let after = path.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
            return Err(io::Error::other("核实期间书籍已替换"));
        }
    }
    if reader.limit() != 0
        || before.len() != after.len()
        || before.modified()? != after.modified()?
        || path.canonicalize()? != path
    {
        return Err(io::Error::other("核实期间书籍已变更"));
    }
    Ok(BookId::from_digest(hash.finalize().into()))
}

struct Conflict {
    path: PathBuf,
    owner: BookId,
    displaced: BTreeSet<BookId>,
}

impl Conflict {
    fn find(claims: &[Claim]) -> Result<Vec<Self>> {
        let mut paths = BTreeMap::<PathBuf, Vec<&Claim>>::new();
        for claim in claims {
            if let Some(path) = claim.resolve()? {
                paths.entry(path).or_default().push(claim);
            }
        }
        let mut conflicts = Vec::new();
        'paths: for (path, group) in paths {
            if group.len() > 1
                && let Ok(owner) = content_id(&path)
                && group.iter().any(|claim| claim.id == owner.as_str())
            {
                let mut displaced = BTreeSet::new();
                for claim in group {
                    // 哈希期间别名本身也可能改指，不能因此隐藏另一个文件上的书。
                    if claim.resolve()?.as_ref() != Some(&path) {
                        continue 'paths;
                    }
                    if claim.id != owner.as_str() {
                        displaced.insert(claim.id.parse().map_err(format_error)?);
                    }
                }
                conflicts.push(Self {
                    path,
                    owner,
                    displaced,
                });
            }
        }
        Ok(conflicts)
    }

    fn apply(self, tx: &Transaction<'_>) -> Result<BTreeSet<BookId>> {
        let path = encode_path(&self.path);
        tx.execute(
            "UPDATE books SET path = ?1, cleanup_pending = 0 WHERE id = ?2",
            params![path, self.owner.as_str()],
        )
        .map_err(database_error)?;
        mark_canonical(tx, self.owner.as_str())?;
        // 胜者原本就在该位置，仍允许同书同址的并行打开。只使其他 ID 对
        // 该路径的请求、以及落败 ID 在任意路径的请求失效。
        record_change(tx, &self.owner, &self.path, true)?;
        for id in &self.displaced {
            tx.execute(
                "UPDATE books SET path = ?1, in_library = 0, cleanup_pending = 1 WHERE id = ?2",
                params![path, id.as_str()],
            )
            .map_err(database_error)?;
            Store::forget_canonical(tx, id)?;
            record_id_change(tx, id)?;
            tx.execute(
                "INSERT INTO library_displaced (book_id, owner_id) VALUES (?1, ?2)",
                params![id.as_str(), self.owner.as_str()],
            )
            .map_err(database_error)?;
        }
        Ok(self.displaced)
    }
}

impl Store {
    // 打开数据库时若文件尚未就绪，后续打开和导入仍能凭核实过的内容解决冲突。
    // 只有已经在该位置的可见 ID 才能作证，另一份副本不能挪走或替换现有登记。
    pub(crate) fn confirm_owner(tx: &Transaction<'_>, book: &Book) -> Result<BTreeSet<BookId>> {
        let mut ids = query_ids(
            tx,
            "SELECT id FROM books WHERE in_library = 1 AND path = ?1",
            [encode_path(&book.path)],
        )?;
        if ids.len() > 1 && ids.remove(&book.id) {
            return Conflict {
                path: book.path.clone(),
                owner: book.id.clone(),
                displaced: ids,
            }
            .apply(tx);
        }
        Ok(BTreeSet::new())
    }

    // 标志和查询使用同一个读快照。旧版在两者之间提交时，本次读取仍属于提交前；
    // 下一次读取会看到待复核标志。只读 CLI 不参与迁移、文件核验或修复。
    pub(crate) fn read_library<T: Default>(
        &self,
        query: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        if self.read_only {
            return self.read(query);
        }
        loop {
            let (revision, claims) = {
                let mut connection = self.writer()?;
                let tx = connection.transaction().map_err(database_error)?;
                if !pending(&tx)? {
                    return query(&tx);
                }
                (latest_revision(&tx)?, snapshot(&tx)?)
            };
            let conflicts = Conflict::find(&claims)?;
            self.write(|tx| {
                // 还要识别核验期间移出再加入，原生路径和可见集合可能完全相同。
                if !pending(tx)? || latest_revision(tx)? != revision || snapshot(tx)? != claims {
                    return Ok(());
                }
                mark_canonical(tx, "")?;
                for conflict in conflicts {
                    conflict.apply(tx)?;
                }
                tx.execute("DELETE FROM library_canonical WHERE book_id = ''", [])
                    .map_err(database_error)?;
                tx.execute("DELETE FROM library_recheck", [])
                    .map_err(database_error)?;
                Ok(())
            })?;
        }
    }
}
