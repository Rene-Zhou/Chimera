use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};

fn main() -> Result<()> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut args = std::env::args_os().skip(1);
    let output = match args.next().as_deref() {
        None => fixtures.join("chm-built/chmcmd"),
        Some(flag) if flag == "--out-dir" => args.next().context("--out-dir 需要目录")?.into(),
        _ => anyhow::bail!("用法: build-fixtures [--out-dir <目录>]"),
    };
    ensure!(
        args.next().is_none(),
        "用法: build-fixtures [--out-dir <目录>]"
    );
    let compiler = std::env::var_os("CHMCMD").unwrap_or_else(|| OsString::from("chmcmd"));
    let source = fixtures.join("chm-src");
    let mut projects = fs::read_dir(&source)?.collect::<std::io::Result<Vec<_>>>()?;
    projects.sort_unstable_by_key(fs::DirEntry::file_name);

    let staging = tempfile::tempdir()?;
    let mut artifacts = Vec::new();
    for project in projects {
        if project.file_type()?.is_dir() {
            let case = project.file_name();
            artifacts.push(compile(&compiler, &project.path(), staging.path(), &case)?);
        }
    }
    ensure!(!artifacts.is_empty(), "没有可编译的样本");

    fs::create_dir_all(&output)?;
    for artifact in artifacts {
        let filename = artifact.file_name().context("样本产物缺少文件名")?;
        fs::copy(&artifact, output.join(filename))?;
    }
    Ok(())
}

fn compile(compiler: &OsStr, project: &Path, staging: &Path, case: &OsStr) -> Result<PathBuf> {
    let directory = staging.join(case);
    copy_project(project, &directory)?;

    let mut project_file = case.to_os_string();
    project_file.push(".hhp");
    let status = Command::new(compiler)
        .arg("--no-html-scan")
        .arg(&project_file)
        .current_dir(&directory)
        .status()
        .with_context(|| format!("无法运行 {}", Path::new(compiler).display()))?;
    ensure!(
        status.success(),
        "{} 编译失败: {status}",
        project_file.to_string_lossy()
    );

    let artifact = directory.join(project_file).with_extension("chm");
    ensure!(artifact.is_file(), "编译器未生成 {}", artifact.display());
    Ok(artifact)
}

fn copy_project(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let destination = target.join(entry.file_name());
        if file_type.is_dir() {
            copy_project(&entry.path(), &destination)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}
