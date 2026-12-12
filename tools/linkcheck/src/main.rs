//! 通过正式容器与内容路径实现测量 CHM 兼容性。

mod corpus;
mod html;
mod measure;
mod objects;
mod policy;
mod report;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Parser;

use crate::corpus::Corpus;
use crate::measure::{Library, Reader};
use crate::report::{Report, Tier};

#[derive(Parser)]
#[command(version, about = "测量 CHM 链接兼容性")]
struct Args {
    /// CHM 文件或递归搜索的目录。
    #[arg(value_name = "路径", required_unless_present = "corpus")]
    paths: Vec<PathBuf>,

    /// 扫描测试语料层级。
    #[arg(long, value_enum)]
    corpus: Option<Corpus>,

    /// 容器读取器，可用 chmlib 在同一统计口径下做差分。
    #[arg(long, value_enum, default_value = "rust")]
    reader: Reader,

    /// JSON 报告的输出路径。
    #[arg(long, default_value = "target/compat-report.json")]
    json: PathBuf,

    /// Markdown 报告的输出路径。
    #[arg(long, default_value = "target/compat-report.md")]
    md: PathBuf,

    /// A 层门槛或样本预期不满足时以非零退出。
    #[arg(long)]
    strict_a: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let inputs = corpus::collect(&args.paths, args.corpus)?;
    let json = report_path(&args.json)?;
    let markdown = report_path(&args.md)?;
    if json == markdown {
        bail!("JSON 和 Markdown 报告需要不同的输出路径");
    }
    if [&json, &markdown].iter().any(|path| corpus::is_chm(path)) {
        bail!("报告的输出路径不能使用 CHM 扩展名");
    }

    let mut library = Library::new(args.reader);
    let mut books = Vec::with_capacity(inputs.books.len());
    for input in &inputs.books {
        let mut stats = library.measure(input);
        if input.tier == Tier::A && stats.opened {
            stats.expected_failures = match input.expected() {
                Ok(expected) => library.check_expected(input, &expected),
                Err(_) => vec!["无法加载 A 层样本预期".to_owned()],
            };
        }
        books.push(stats);
    }
    let report = Report::new(books, inputs.skipped, inputs.missing_b, args.reader);
    let mut serialized = serde_json::to_vec_pretty(&report)?;
    serialized.push(b'\n');
    fs::write(json, serialized).context("无法写入 JSON 报告")?;
    fs::write(markdown, report.markdown()).context("无法写入 Markdown 报告")?;

    if args.strict_a && !report.passes_a() {
        bail!("A 层门槛未通过或没有 A 层样本，详见报告");
    }
    Ok(())
}

fn report_path(path: &Path) -> Result<PathBuf> {
    if let Ok(path) = path.canonicalize() {
        return Ok(path);
    }
    let name = path.file_name().context("报告路径缺少文件名")?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(parent
        .canonicalize()
        .context("无法访问报告输出目录")?
        .join(name))
}
