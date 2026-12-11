//! 通过参考容器读取器测量 CHM 兼容性基线。

mod baseline;
mod corpus;
mod html;
mod measure;
mod report;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Parser;

use crate::corpus::Corpus;
use crate::measure::Library;
use crate::report::{Report, Tier};

#[derive(Parser)]
#[command(version, about = "测量 CHM 链接兼容性基线")]
struct Args {
    /// CHM 文件或递归搜索的目录。
    #[arg(value_name = "路径", required_unless_present = "corpus")]
    paths: Vec<PathBuf>,

    /// 扫描测试语料层级。
    #[arg(long, value_enum)]
    corpus: Option<Corpus>,

    /// JSON 报告的输出路径。
    #[arg(long, default_value = "compat-report.json")]
    json: PathBuf,

    /// Markdown 报告的输出路径。
    #[arg(long, default_value = "compat-report.md")]
    md: PathBuf,

    /// 根据样本的 expected.json 校验 A 层链接与锚点。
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

    let mut library = Library::default();
    let mut books = Vec::with_capacity(inputs.books.len());
    let mut strict_failures = Vec::new();
    let mut checked_a = 0;
    for input in &inputs.books {
        let stats = library.measure(input);
        if args.strict_a && input.tier == Tier::A {
            checked_a += 1;
            if !stats.opened || stats.html_errors != 0 {
                strict_failures.push(format!("{} 无法完整读取", input.id));
            }
            let expected = input.expected().with_context(|| input.id.clone())?;
            strict_failures.extend(
                library
                    .check_expected(input, &expected)
                    .into_iter()
                    .map(|failure| format!("{}　{failure}", input.id)),
            );
        }
        books.push(stats);
    }
    let report = Report::new(books, inputs.skipped);
    let mut serialized = serde_json::to_vec_pretty(&report)?;
    serialized.push(b'\n');
    fs::write(json, serialized).context("无法写入 JSON 报告")?;
    fs::write(markdown, report.markdown()).context("无法写入 Markdown 报告")?;

    if args.strict_a && checked_a == 0 {
        bail!("严格检查需要至少一个 A 层样本");
    }
    if !strict_failures.is_empty() {
        bail!("A 层预期校验失败\n{}", strict_failures.join("\n"));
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
