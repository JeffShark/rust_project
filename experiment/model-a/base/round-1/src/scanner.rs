use crate::model::{ErrorRecord, FileEntry, ScanReport};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// 递归扫描普通文件。隐藏文件不做特殊过滤，符号链接直接跳过。
/// `excluded` 用于排除索引文件自身，避免每次保存索引都被当成目录变化。
pub fn scan_directory(
    root: &Path,
    excluded: Option<&Path>,
) -> io::Result<(Vec<FileEntry>, ScanReport)> {
    let root_meta = fs::symlink_metadata(root)?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("扫描根目录必须是真实目录: {}", root.display()),
        ));
    }

    let mut files = Vec::new();
    let mut report = ScanReport::default();
    visit_directory(root, root, excluded, &mut files, &mut report);
    files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    report.success = files.len();
    Ok((files, report))
}

fn visit_directory(
    directory: &Path,
    root: &Path,
    excluded: Option<&Path>,
    files: &mut Vec<FileEntry>,
    report: &mut ScanReport,
) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            push_error(report, root, directory, error);
            return;
        }
    };

    for item in entries {
        let entry = match item {
            Ok(entry) => entry,
            Err(error) => {
                push_error(report, root, directory, error);
                continue;
            }
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                push_error(report, root, &path, error);
                continue;
            }
        };

        // file_type 不跟随符号链接，因此链接文件和链接目录都不会越出根目录。
        if file_type.is_symlink() {
            report.skipped += 1;
            continue;
        }
        if file_type.is_dir() {
            visit_directory(&path, root, excluded, files, report);
            continue;
        }
        if !file_type.is_file() {
            report.skipped += 1;
            continue;
        }
        if excluded == Some(path.as_path()) {
            report.skipped += 1;
            continue;
        }

        match read_entry(&path, root) {
            Ok(file) => files.push(file),
            Err(error) => push_error(report, root, &path, error),
        }
    }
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

fn push_error(report: &mut ScanReport, root: &Path, path: &Path, error: io::Error) {
    report.errors.push(ErrorRecord {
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

        let (files, report) = scan_directory(temp.path(), None).unwrap();
        let paths: Vec<_> = files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();

        assert_eq!(paths, [".hidden", "empty", "sub/a.TXT"]);
        assert_eq!(files[2].extension.as_deref(), Some("TXT"));
        assert_eq!(files[2].size, 3);
        assert_eq!(report.success, 3);
        assert_eq!(report.failed(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn skips_symbolic_links() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("real.txt"), b"real").unwrap();
        symlink(temp.path().join("real.txt"), temp.path().join("link.txt")).unwrap();

        let (files, report) = scan_directory(temp.path(), None).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(report.skipped, 1);
    }
}
