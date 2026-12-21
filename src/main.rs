use clap::{Parser, Subcommand};
use file_tool::content::search_content;
use file_tool::duplicates::analyze;
use file_tool::index::{Index, compare};
use file_tool::query::{Query, search};
use file_tool::scanner::scan_directory;
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "file-tool", version, about = "文件检索与重复文件分析工具")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 扫描目录、保存索引，并与已有索引比较新增/修改/删除。
    Scan {
        root: PathBuf,
        #[arg(short, long, default_value = "file-index.json")]
        index: PathBuf,
    },
    /// 从已保存索引执行组合查询，四类条件按 AND 组合。
    Search {
        #[arg(short, long, default_value = "file-index.json")]
        index: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, help = "不含点的扩展名，区分大小写")]
        extension: Option<String>,
        #[arg(long)]
        min_size: Option<u64>,
        #[arg(long)]
        max_size: Option<u64>,
    },
    /// 按内容分析重复文件并统计理论可节省空间。
    Duplicates {
        #[arg(short, long, default_value = "file-index.json")]
        index: PathBuf,
    },
    /// 扩展功能：按行搜索 UTF-8 文本，区分大小写。
    Content {
        needle: String,
        #[arg(short, long, default_value = "file-index.json")]
        index: PathBuf,
    },
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("错误: {error}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    match cli.command {
        Command::Scan { root, index } => scan_command(&root, &index)?,
        Command::Search {
            index,
            name,
            extension,
            min_size,
            max_size,
        } => {
            let query = Query {
                name,
                extension,
                min_size,
                max_size,
            };
            query.validate().map_err(io::Error::other)?;
            let index = Index::load(&index)?;
            let result = search(&index.files, &query);
            for file in &result {
                println!(
                    "{}\t{} 字节\t修改时间 {} ms",
                    file.relative_path, file.size, file.modified_ms
                );
            }
            println!("共匹配 {} 个文件", result.len());
        }
        Command::Duplicates { index } => {
            let index = Index::load(&index)?;
            let report = analyze(&index.root, &index.files);
            for (number, group) in report.groups.iter().enumerate() {
                println!(
                    "重复组 {}：单文件 {} 字节，保留一份可节省 {} 字节",
                    number + 1,
                    group.size,
                    group.savings_bytes
                );
                for path in &group.paths {
                    println!("  {path}");
                }
            }
            println!(
                "共 {} 个重复组，理论可节省 {} 字节",
                report.groups.len(),
                report.total_savings_bytes
            );
            print_errors(&report.errors);
        }
        Command::Content { needle, index } => {
            if needle.is_empty() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "搜索文本不能为空").into());
            }
            let index = Index::load(&index)?;
            let report = search_content(&index.root, &index.files, &needle);
            for matched in &report.matches {
                println!("{}:{}:{}", matched.path, matched.line, matched.text);
            }
            for skipped in &report.skipped {
                println!("跳过（{}）: {}", skipped.reason, skipped.path);
            }
            print_errors(&report.errors);
            println!(
                "共 {} 行匹配，跳过 {} 个文件",
                report.matches.len(),
                report.skipped.len()
            );
        }
    }
    Ok(())
}

fn scan_command(root: &Path, index_path: &Path) -> Result<(), Box<dyn Error>> {
    let root = fs::canonicalize(root)?;
    let index_path = absolute_index_path(index_path)?;
    let old = Index::load_if_exists(&index_path)?;
    if let Some(old) = &old {
        if old.root != root {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "索引根目录为 {}，与本次 {} 不一致，请换一个索引路径",
                    old.root.display(),
                    root.display()
                ),
            )
            .into());
        }
    }

    let (files, scan_report) = scan_directory(&root, Some(&index_path))?;
    let new = Index::new(root, files);
    let update = compare(old.as_ref(), &new);
    new.save(&index_path)?;

    println!(
        "扫描完成：成功 {}，跳过 {}，失败 {}",
        scan_report.success,
        scan_report.skipped,
        scan_report.failed()
    );
    print_errors(&scan_report.errors);
    println!(
        "索引已保存到 {}（新增 {}，修改 {}，删除 {}）",
        index_path.display(),
        update.added.len(),
        update.modified.len(),
        update.deleted.len()
    );
    print_changes("新增", &update.added);
    print_changes("修改", &update.modified);
    print_changes("删除", &update.deleted);
    Ok(())
}

fn absolute_index_path(path: &Path) -> io::Result<PathBuf> {
    if path.exists() {
        return fs::canonicalize(path);
    }
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "索引路径必须包含文件名"))?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    Ok(fs::canonicalize(parent)?.join(file_name))
}

fn print_errors(errors: &[file_tool::model::ErrorRecord]) {
    for error in errors {
        eprintln!("读取失败 {}: {}", error.path, error.message);
    }
}

fn print_changes(label: &str, paths: &[String]) {
    for path in paths {
        println!("  {label}: {path}");
    }
}
