use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Parser)]
#[command(name = "file-tool-b", version, about = "文件检索与重复文件分析工具（模型 B 基线）")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Scan {
        root: PathBuf,
        #[arg(short, long, default_value = "file-index.json")]
        index: PathBuf,
    },
    Search {
        #[arg(short, long, default_value = "file-index.json")]
        index: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        extension: Option<String>,
        #[arg(long)]
        min_size: Option<u64>,
        #[arg(long)]
        max_size: Option<u64>,
    },
    Duplicates {
        #[arg(short, long, default_value = "file-index.json")]
        index: PathBuf,
    },
    Content {
        needle: String,
        #[arg(short, long, default_value = "file-index.json")]
        index: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileInfo {
    relative_path: String,
    name: String,
    extension: Option<String>,
    size: u64,
    modified_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Index {
    version: u32,
    root: PathBuf,
    files: Vec<FileInfo>,
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("错误: {error}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    match cli.command {
        Command::Scan { root, index } => scan(&root, &index),
        Command::Search {
            index,
            name,
            extension,
            min_size,
            max_size,
        } => {
            if extension.as_deref().is_some_and(|value| value.contains('.')) {
                return Err("扩展名不含点".into());
            }
            if let (Some(min), Some(max)) = (min_size, max_size) {
                if min > max {
                    return Err("最小大小不能大于最大大小".into());
                }
            }
            let index = load_index(&index)?;
            let result = query(&index.files, name.as_deref(), extension.as_deref(), min_size, max_size);
            for file in &result {
                println!("{}\t{} 字节\t修改时间 {} ms", file.relative_path, file.size, file.modified_ms);
            }
            println!("共匹配 {} 个文件", result.len());
            Ok(())
        }
        Command::Duplicates { index } => {
            let index = load_index(&index)?;
            duplicates(&index);
            Ok(())
        }
        Command::Content { needle, index } => {
            if needle.is_empty() {
                return Err("搜索文本不能为空".into());
            }
            let index = load_index(&index)?;
            content_search(&index, &needle)
        }
    }
}

/// 组合查询：四类条件按 AND 组合，返回记录引用并按相对路径排序，不修改输入。
fn query<'a>(
    files: &'a [FileInfo],
    name: Option<&str>,
    extension: Option<&str>,
    min_size: Option<u64>,
    max_size: Option<u64>,
) -> Vec<&'a FileInfo> {
    let mut result: Vec<&FileInfo> = files
        .iter()
        .filter(|file| {
            name.map_or(true, |name| file.name.contains(name))
                && extension.map_or(true, |extension| file.extension.as_deref() == Some(extension))
                && min_size.map_or(true, |min| file.size >= min)
                && max_size.map_or(true, |max| file.size <= max)
        })
        .collect();
    result.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    result
}

fn scan(root: &Path, index_path: &Path) -> Result<(), Box<dyn Error>> {
    let root = fs::canonicalize(root)?;
    let index_path = if index_path.exists() {
        fs::canonicalize(index_path)?
    } else {
        index_path.to_path_buf()
    };
    let old = if index_path.exists() {
        Some(load_index(&index_path)?)
    } else {
        None
    };

    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut skipped = 0;
    visit(&root, &root, &index_path, &mut files, &mut skipped, &mut errors);
    files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    let index = Index {
        version: 1,
        root,
        files,
    };

    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut deleted = Vec::new();
    match &old {
        None => added = index.files.iter().map(|f| f.relative_path.clone()).collect(),
        Some(old) => {
            let old_map: BTreeMap<&str, &FileInfo> =
                old.files.iter().map(|f| (f.relative_path.as_str(), f)).collect();
            let new_map: BTreeMap<&str, &FileInfo> =
                index.files.iter().map(|f| (f.relative_path.as_str(), f)).collect();
            for (path, file) in &new_map {
                match old_map.get(path) {
                    None => added.push((*path).to_owned()),
                    Some(previous) if previous != file => modified.push((*path).to_owned()),
                    Some(_) => {}
                }
            }
            for path in old_map.keys() {
                if !new_map.contains_key(path) {
                    deleted.push((*path).to_owned());
                }
            }
        }
    }

    let parent = index_path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&index_path, serde_json::to_string_pretty(&index)? + "\n")?;

    println!(
        "扫描完成：成功 {}，跳过 {}，失败 {}",
        index.files.len(),
        skipped,
        errors.len()
    );
    for error in &errors {
        eprintln!("读取失败 {}: {}", error.0, error.1);
    }
    println!("新增 {}，修改 {}，删除 {}", added.len(), modified.len(), deleted.len());
    for path in added {
        println!("  新增: {path}");
    }
    for path in modified {
        println!("  修改: {path}");
    }
    for path in deleted {
        println!("  删除: {path}");
    }
    Ok(())
}

fn visit(
    directory: &Path,
    root: &Path,
    index_path: &Path,
    files: &mut Vec<FileInfo>,
    skipped: &mut usize,
    errors: &mut Vec<(String, String)>,
) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            errors.push((display_rel(directory, root), error.to_string()));
            return;
        }
    };
    for item in entries {
        let entry = match item {
            Ok(entry) => entry,
            Err(error) => {
                errors.push((display_rel(directory, root), error.to_string()));
                continue;
            }
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                errors.push((display_rel(&path, root), error.to_string()));
                continue;
            }
        };
        if file_type.is_symlink() {
            *skipped += 1;
            continue;
        }
        if file_type.is_dir() {
            visit(&path, root, index_path, files, skipped, errors);
            continue;
        }
        if !file_type.is_file() {
            *skipped += 1;
            continue;
        }
        if path == index_path {
            *skipped += 1;
            continue;
        }
        match read_info(&path, root) {
            Ok(info) => files.push(info),
            Err(error) => errors.push((display_rel(&path, root), error.to_string())),
        }
    }
}

fn read_info(path: &Path, root: &Path) -> io::Result<FileInfo> {
    let metadata = fs::metadata(path)?;
    let modified_ms = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis() as u64;
    Ok(FileInfo {
        relative_path: display_rel(path, root),
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        extension: path
            .extension()
            .map(|extension| extension.to_string_lossy().into_owned()),
        size: metadata.len(),
        modified_ms,
    })
}

fn display_rel(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn load_index(path: &Path) -> Result<Index, Box<dyn Error>> {
    let text = fs::read_to_string(path)?;
    let index: Index = serde_json::from_str(&text)?;
    if index.version != 1 {
        return Err(format!("不支持的索引版本: {}", index.version).into());
    }
    Ok(index)
}

fn duplicates(index: &Index) {
    let mut by_size: BTreeMap<u64, Vec<&FileInfo>> = BTreeMap::new();
    for file in &index.files {
        by_size.entry(file.size).or_default().push(file);
    }

    let mut groups: Vec<(u64, Vec<String>, u128)> = Vec::new();
    let mut errors = 0usize;
    for (size, mut candidates) in by_size {
        if candidates.len() < 2 {
            continue;
        }
        candidates.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        let mut by_hash: BTreeMap<String, Vec<&FileInfo>> = BTreeMap::new();
        for file in candidates {
            match hash_file(&index.root.join(&file.relative_path)) {
                Ok(digest) => by_hash.entry(digest).or_default().push(file),
                Err(error) => {
                    errors += 1;
                    eprintln!("读取失败 {}: {}", file.relative_path, error);
                }
            }
        }
        for (_, same_hash) in by_hash {
            if same_hash.len() < 2 {
                continue;
            }
            let mut confirmed: Vec<Vec<&FileInfo>> = Vec::new();
            for candidate in same_hash {
                let mut found = false;
                for group in &mut confirmed {
                    let left = index.root.join(&group[0].relative_path);
                    let right = index.root.join(&candidate.relative_path);
                    match files_equal(&left, &right) {
                        Ok(true) => {
                            group.push(candidate);
                            found = true;
                            break;
                        }
                        Ok(false) => {}
                        Err(error) => {
                            errors += 1;
                            eprintln!("核验失败 {}: {}", candidate.relative_path, error);
                            found = true;
                            break;
                        }
                    }
                }
                if !found {
                    confirmed.push(vec![candidate]);
                }
            }
            for group in confirmed {
                if group.len() < 2 {
                    continue;
                }
                let mut paths: Vec<String> =
                    group.iter().map(|file| file.relative_path.clone()).collect();
                paths.sort();
                let savings = u128::from(size) * (paths.len() as u128 - 1);
                groups.push((size, paths, savings));
            }
        }
    }

    groups.sort_by(|a, b| a.1[0].cmp(&b.1[0]));
    let total: u128 = groups.iter().map(|group| group.2).sum();
    for (number, (size, paths, savings)) in groups.iter().enumerate() {
        println!("重复组 {}：单文件 {} 字节，保留一份可节省 {} 字节", number + 1, size, savings);
        for path in paths {
            println!("  {path}");
        }
    }
    println!("共 {} 个重复组，理论可节省 {} 字节", groups.len(), total);
    if errors > 0 {
        eprintln!("共 {} 个文件读取或核验失败", errors);
    }
}

fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn files_equal(left_path: &Path, right_path: &Path) -> io::Result<bool> {
    let mut left = BufReader::with_capacity(64 * 1024, File::open(left_path)?);
    let mut right = BufReader::with_capacity(64 * 1024, File::open(right_path)?);
    loop {
        let left_buffer = left.fill_buf()?;
        let right_buffer = right.fill_buf()?;
        if left_buffer.is_empty() || right_buffer.is_empty() {
            return Ok(left_buffer.is_empty() && right_buffer.is_empty());
        }
        let count = left_buffer.len().min(right_buffer.len());
        if left_buffer[..count] != right_buffer[..count] {
            return Ok(false);
        }
        left.consume(count);
        right.consume(count);
    }
}

fn content_search(index: &Index, needle: &str) -> Result<(), Box<dyn Error>> {
    let mut files: Vec<&FileInfo> = index.files.iter().collect();
    files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    let mut matched_lines = 0usize;
    let mut skipped = 0usize;
    for file in files {
        let bytes = match fs::read(index.root.join(&file.relative_path)) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("读取失败 {}: {}", file.relative_path, error);
                continue;
            }
        };
        if bytes.contains(&0) {
            println!("跳过（二进制文件）: {}", file.relative_path);
            skipped += 1;
            continue;
        }
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                println!("跳过（非 UTF-8 文件）: {}", file.relative_path);
                skipped += 1;
                continue;
            }
        };
        for (number, line) in text.lines().enumerate() {
            if line.contains(needle) {
                println!("{}:{}:{}", file.relative_path, number + 1, line);
                matched_lines += 1;
            }
        }
    }
    println!("共 {} 行匹配，跳过 {} 个文件", matched_lines, skipped);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(path: &str, name: &str, extension: Option<&str>, size: u64) -> FileInfo {
        FileInfo {
            relative_path: path.into(),
            name: name.into(),
            extension: extension.map(str::to_owned),
            size,
            modified_ms: 0,
        }
    }

    #[test]
    fn query_combines_conditions_and_sorts() {
        let files = vec![
            info("z.rs", "main.rs", Some("rs"), 10),
            info("a.rs", "main.rs", Some("rs"), 10),
            info("b.txt", "main.txt", Some("txt"), 10),
            info("c.rs", "Main.rs", Some("rs"), 10),
            info("d.rs", "main.rs", Some("rs"), 9),
        ];
        let result = query(&files, Some("main"), Some("rs"), Some(10), Some(10));
        let paths: Vec<_> = result.iter().map(|file| file.relative_path.as_str()).collect();
        assert_eq!(paths, ["a.rs", "z.rs"]);
    }

    #[test]
    fn query_keeps_input_order() {
        let files = vec![info("z", "z", None, 1), info("a", "a", None, 1)];
        let result = query(&files, None, None, None, None);
        assert_eq!(result[0].relative_path, "a");
        assert_eq!(files[0].relative_path, "z");
    }

    #[test]
    fn duplicate_confirmation_requires_equal_bytes() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a"), b"same").unwrap();
        fs::write(temp.path().join("b"), b"same").unwrap();
        fs::write(temp.path().join("c"), b"diff").unwrap();
        assert!(files_equal(&temp.path().join("a"), &temp.path().join("b")).unwrap());
        assert!(!files_equal(&temp.path().join("a"), &temp.path().join("c")).unwrap());
        assert_eq!(hash_file(&temp.path().join("a")).unwrap(), hash_file(&temp.path().join("b")).unwrap());
        assert_ne!(hash_file(&temp.path().join("a")).unwrap(), hash_file(&temp.path().join("c")).unwrap());
    }

    #[test]
    fn content_search_skips_binary_and_invalid_utf8() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a.txt"), "line1\nneedle\n").unwrap();
        fs::write(temp.path().join("bin.dat"), b"needle\0").unwrap();
        fs::write(temp.path().join("bad.txt"), [0xff, 0xfe]).unwrap();
        let index = Index {
            version: 1,
            root: temp.path().to_path_buf(),
            files: vec![
                info("a.txt", "a.txt", Some("txt"), 13),
                info("bin.dat", "bin.dat", Some("dat"), 7),
                info("bad.txt", "bad.txt", Some("txt"), 2),
            ],
        };
        assert!(content_search(&index, "needle").is_ok());
    }
}
