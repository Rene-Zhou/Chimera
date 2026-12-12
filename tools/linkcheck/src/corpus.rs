use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chimera_testkit::{Expected, fixtures_dir};
use clap::ValueEnum;
use serde::Deserialize;

use crate::report::Tier;

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Corpus {
    A,
    B,
    C,
    All,
}

impl Corpus {
    fn tiers(self) -> &'static [Tier] {
        match self {
            Self::A => &[Tier::A],
            Self::B => &[Tier::B],
            Self::C => &[Tier::C],
            Self::All => &[Tier::A, Tier::B, Tier::C],
        }
    }
}

pub(crate) struct Input {
    pub(crate) path: PathBuf,
    pub(crate) tier: Tier,
    pub(crate) id: String,
}

impl Input {
    pub(crate) fn expected(&self) -> Result<Expected> {
        let case = self.path.file_stem().context("无法识别 A 层样本编号")?;
        Expected::load(
            fixtures_dir()
                .join("chm-src")
                .join(case)
                .join("expected.json"),
        )
        .context("无法加载 A 层样本预期")
    }
}

pub(crate) struct Inputs {
    pub(crate) books: Vec<Input>,
    pub(crate) skipped: Vec<Tier>,
    pub(crate) missing_b: Vec<String>,
}

#[derive(Deserialize)]
struct Manifest {
    book: Vec<ManifestBook>,
}

#[derive(Deserialize)]
struct ManifestBook {
    id: String,
}

pub(crate) fn collect(paths: &[PathBuf], corpus: Option<Corpus>) -> Result<Inputs> {
    let fixtures = fixtures_dir();
    let a = fixtures.join("chm-built");
    let b = fixtures.join("corpus-b");
    let c = fixtures.join("corpus-c");
    let b_override = std::env::var_os("CHIMERA_CORPUS_B").map(PathBuf::from);
    let c_override = std::env::var_os("CHIMERA_CORPUS_C").map(PathBuf::from);

    let roots = [
        (Tier::C, c_override.as_deref().unwrap_or(&c)),
        (Tier::C, &c),
        (Tier::A, &a),
        (Tier::B, b_override.as_deref().unwrap_or(&b)),
        (Tier::B, &b),
    ];
    let canonical_roots: Vec<_> = roots
        .iter()
        .filter_map(|(tier, path)| path.canonicalize().ok().map(|path| (*tier, path)))
        .collect();
    let mut files = BTreeMap::new();
    let mut skipped = Vec::new();
    if let Some(corpus) = corpus {
        for &tier in corpus.tiers() {
            let (_, root) = roots.iter().find(|(kind, _)| *kind == tier).unwrap();
            match root.canonicalize() {
                Ok(root) => walk(&root, tier == Tier::C, &mut files)
                    .map_err(|_| anyhow::anyhow!("无法遍历 {} 层语料", tier.label()))?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound && tier != Tier::A => {
                    skipped.push(tier);
                }
                Err(_) => bail!("无法访问 {} 层语料目录", tier.label()),
            }
        }
    }
    for (index, path) in paths.iter().enumerate() {
        let private = in_conventional_private_dir(path);
        let path = path
            .canonicalize()
            .map_err(|_| anyhow::anyhow!("无法访问第 {} 个输入路径", index + 1))?;
        if path.is_file() && !is_chm(&path) {
            bail!("第 {} 个输入文件的扩展名不是 CHM", index + 1);
        }
        walk(&path, private, &mut files)
            .map_err(|_| anyhow::anyhow!("无法遍历第 {} 个输入路径", index + 1))?;
    }

    let mut other_count = 0;
    let mut books = Vec::new();
    for (path, private) in files {
        let tier = canonical_roots
            .iter()
            .find(|(_, root)| path.starts_with(root));
        let (tier, id) = if private
            || in_conventional_private_dir(&path)
            || tier.is_some_and(|(tier, _)| *tier == Tier::C)
        {
            (Tier::C, String::new())
        } else if let Some((tier, root)) = tier {
            let name = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
            (*tier, name.replace(std::path::MAIN_SEPARATOR, "/"))
        } else {
            other_count += 1;
            (Tier::Other, format!("U{other_count}"))
        };
        books.push(Input { path, tier, id });
    }
    if let Some(corpus) = corpus {
        for &tier in corpus.tiers() {
            if tier != Tier::A
                && !skipped.contains(&tier)
                && !books.iter().any(|book| book.tier == tier)
            {
                skipped.push(tier);
            }
        }
    }
    skipped.retain(|tier| !books.iter().any(|book| book.tier == *tier));
    skipped.sort();
    if books.is_empty() && skipped.is_empty() {
        bail!("输入中未找到 CHM 文件");
    }
    books.sort_by_key(|book| book.tier);
    let mut missing_b = Vec::new();
    if corpus.is_some_and(|selection| selection.tiers().contains(&Tier::B)) {
        let manifest: Manifest = toml::from_str(include_str!("../../../fixtures/corpus-b.toml"))
            .context("无法解析 B 层语料清单")?;
        for book in manifest.book {
            let name = format!("{}.chm", book.id);
            if !books.iter().any(|input| {
                input.tier == Tier::B
                    && input
                        .path
                        .file_name()
                        .is_some_and(|file| file.eq_ignore_ascii_case(&name))
            }) {
                missing_b.push(book.id);
            }
        }
    }
    Ok(Inputs {
        books,
        skipped,
        missing_b,
    })
}

fn walk(path: &Path, private: bool, files: &mut BTreeMap<PathBuf, bool>) -> std::io::Result<()> {
    let mut pending = vec![path.to_owned()];
    while let Some(path) = pending.pop() {
        if path.is_file() && is_chm(&path) {
            files
                .entry(path)
                .and_modify(|known| *known |= private)
                .or_insert(private);
            continue;
        }
        for child in fs::read_dir(path)? {
            let child = child?;
            let kind = child.file_type()?;
            let path = child.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && is_chm(&path) {
                let private = private || in_conventional_private_dir(&path);
                files
                    .entry(path)
                    .and_modify(|known| *known |= private)
                    .or_insert(private);
            }
        }
    }
    Ok(())
}

fn in_conventional_private_dir(path: &Path) -> bool {
    path.iter().zip(path.iter().skip(1)).any(|(parent, name)| {
        parent.eq_ignore_ascii_case("fixtures") && name.eq_ignore_ascii_case("corpus-c")
    })
}

pub(crate) fn is_chm(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("chm"))
}
