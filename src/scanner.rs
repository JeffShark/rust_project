use crate::model::{ErrorRecord, FileEntry, ScanReport};
use std::fs;
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// 一次目录扫描的结果。
/// `report.errors` 是全部错误摘要；`failed_dirs` 与 `failed_files` 供索引合并时判断
/// 哪些旧记录应保留为“待核验”，而不是直接当作已删除。
#[derive(Debug, Default)]
pub struct ScanOutcome {
    pub files: Vec<FileEntry>,
    pub report: ScanReport,
    /// 枚举失败的子目录相对路径（统一 `/` 分隔）。
    pub failed_dirs: Vec<String>,
    /// 元数据或文件类型读取失败的路径及原因。
    pub failed_files: Vec<ErrorRecord>,
}

/// 递归扫描普通文件。隐藏文件不做特殊过滤，符号链接直接跳过。
/// `excluded` 用于排除索引文件自身及其未提交的临时文件。
///
/// 根目录无法访问时直接返回 `Err`，由调用方终止流程、不提交新索引；
/// 子目录枚举失败只记录并继续扫描其他可访问区域。
pub fn scan_directory(root: &Path, excluded: Option<&Path>) -> io::Result<ScanOutcome> {
    let root_meta = fs::symlink_metadata(root)?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("扫描根目录必须是真实目录: {}", root.display()),
        ));
    }

    // 根目录单独读取：失败必须向上传播，不能像子目录一样只记录错误后返回空列表。
    let root_entries = fs::read_dir(root).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("无法读取根目录 {}: {error}", root.display()),
        )
    })?;

    let mut outcome = ScanOutcome::default();
    visit_entries(root_entries, root, root, excluded, &mut outcome);
    outcome
        .files
        .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    outcome.report.success = outcome.files.len();
    outcome.failed_dirs.sort();
    outcome.failed_dirs.dedup();
    Ok(outcome)
}

fn visit_directory(
    directory: &Path,
    root: &Path,
    excluded: Option<&Path>,
    outcome: &mut ScanOutcome,
) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            push_error(outcome, root, directory, &error);
            outcome.failed_dirs.push(relative_display(directory, root));
            return;
        }
    };
    visit_entries(entries, directory, root, excluded, outcome);
}

fn visit_entries(
    entries: fs::ReadDir,
    directory: &Path,
    root: &Path,
    excluded: Option<&Path>,
    outcome: &mut ScanOutcome,
) {
    for item in entries {
        let entry = match item {
            Ok(entry) => entry,
            Err(error) => {
                // 目录项读取异常：把当前目录记为未完整枚举，避免误删其下旧记录。
                push_error(outcome, root, directory, &error);
                outcome.failed_dirs.push(relative_display(directory, root));
                continue;
            }
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                push_error(outcome, root, &path, &error);
                outcome.failed_files.push(ErrorRecord {
                    path: relative_display(&path, root),
                    message: error.to_string(),
                });
                continue;
            }
        };

        // file_type 不跟随符号链接，因此链接文件和链接目录都不会越出根目录。
        if file_type.is_symlink() {
            outcome.report.skipped += 1;
            continue;
        }
        if file_type.is_dir() {
            visit_directory(&path, root, excluded, outcome);
            continue;
        }
        if !file_type.is_file() {
            outcome.report.skipped += 1;
            continue;
        }
        if is_excluded(&path, excluded) {
            outcome.report.skipped += 1;
            continue;
        }

        match read_entry(&path, root) {
            Ok(file) => outcome.files.push(file),
            Err(error) => {
                push_error(outcome, root, &path, &error);
                outcome.failed_files.push(ErrorRecord {
                    path: relative_display(&path, root),
                    message: error.to_string(),
                });
            }
        }
    }
}

/// 排除索引文件本身以及遗留的未提交临时文件（`<索引名>.tmp.<pid>`）。
fn is_excluded(path: &Path, excluded: Option<&Path>) -> bool {
    let Some(excluded) = excluded else {
        return false;
    };
    if path == excluded {
        return true;
    }
    if path.parent() == excluded.parent() {
        if let (Some(name), Some(index_name)) = (
            path.file_name().and_then(|name| name.to_str()),
            excluded.file_name().and_then(|name| name.to_str()),
        ) {
            return name.starts_with(&format!("{index_name}.tmp."));
        }
    }
    false
}

fn read_entry(path: &Path, root: &Path) -> io::Result<FileEntry> {
    let metadata = fs::metadata(path)?;
    let modified_ms = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX);
    let relative_path = relative_display(path, root);

    Ok(FileEntry {
        relative_path,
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

fn relative_display(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn push_error(outcome: &mut ScanOutcome, root: &Path, path: &Path, error: &io::Error) {
    outcome.report.errors.push(ErrorRecord {
        path: relative_display(path, root),
        message: error.to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    fn scans_nested_and_dot_files() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("sub")).unwrap();
        fs::write(temp.path().join(".hidden"), b"hidden").unwrap();
        fs::write(temp.path().join("sub/a.TXT"), b"abc").unwrap();
        File::create(temp.path().join("empty")).unwrap();

        let outcome = scan_directory(temp.path(), None).unwrap();
        let paths: Vec<_> = outcome
            .files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();

        assert_eq!(paths, [".hidden", "empty", "sub/a.TXT"]);
        assert_eq!(outcome.files[2].extension.as_deref(), Some("TXT"));
        assert_eq!(outcome.files[2].size, 3);
        assert_eq!(outcome.report.success, 3);
        assert_eq!(outcome.report.failed(), 0);
    }

    #[test]
    fn missing_root_is_an_error_not_an_empty_scan() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("not-there");
        assert!(scan_directory(&missing, None).is_err());
    }

    #[test]
    fn excludes_index_file_and_uncommitted_temp_files() {
        let temp = tempfile::tempdir().unwrap();
        let index = temp.path().join("file-index.json");
        fs::write(&index, b"{}").unwrap();
        fs::write(temp.path().join("file-index.json.tmp.123"), b"tmp").unwrap();
        fs::write(temp.path().join("a.txt"), b"a").unwrap();

        let outcome = scan_directory(temp.path(), Some(&index)).unwrap();
        let paths: Vec<_> = outcome
            .files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();
        assert_eq!(paths, ["a.txt"]);
        assert_eq!(outcome.report.skipped, 2);
    }

    #[cfg(unix)]
    #[test]
    fn skips_symbolic_links() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("real.txt"), b"real").unwrap();
        symlink(temp.path().join("real.txt"), temp.path().join("link.txt")).unwrap();

        let outcome = scan_directory(temp.path(), None).unwrap();
        assert_eq!(outcome.files.len(), 1);
        assert_eq!(outcome.report.skipped, 1);
    }
}
