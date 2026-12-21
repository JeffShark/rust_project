use crate::index::IndexRecord;
use crate::model::{ErrorRecord, FileEntry, RecordState};
use std::fs;

#[derive(Debug, PartialEq, Eq)]
pub struct ContentMatch {
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SkippedFile {
    pub path: String,
    pub reason: &'static str,
}

#[derive(Debug, Default)]
pub struct ContentReport {
    pub matches: Vec<ContentMatch>,
    pub skipped: Vec<SkippedFile>,
    pub errors: Vec<ErrorRecord>,
}

/// 扩展功能：按行做区分大小写的子串搜索。
/// 先完整读取并验证 UTF-8，避免输出部分结果后才发现文件编码无效。
pub fn search_content(root: &std::path::Path, files: &[FileEntry], needle: &str) -> ContentReport {
    search_files(root, files.iter(), needle)
}

/// 第二阶段入口：只搜索本次确认存在（Confirmed）的记录，待核验记录直接跳过不读取。
pub fn search_confirmed(
    root: &std::path::Path,
    records: &[IndexRecord],
    needle: &str,
) -> ContentReport {
    search_files(
        root,
        records
            .iter()
            .filter(|record| record.state == RecordState::Confirmed)
            .map(|record| &record.entry),
        needle,
    )
}

fn search_files<'a>(
    root: &std::path::Path,
    files: impl Iterator<Item = &'a FileEntry>,
    needle: &str,
) -> ContentReport {
    let mut report = ContentReport::default();
    let mut sorted: Vec<_> = files.collect();
    sorted.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    for file in sorted {
        let bytes = match fs::read(root.join(&file.relative_path)) {
            Ok(bytes) => bytes,
            Err(error) => {
                report.errors.push(ErrorRecord {
                    path: file.relative_path.clone(),
                    message: error.to_string(),
                });
                continue;
            }
        };
        // 含 NUL 是简单、明确的二进制启发式；非 UTF-8 则交给标准库严格验证。
        if bytes.contains(&0) {
            report.skipped.push(SkippedFile {
                path: file.relative_path.clone(),
                reason: "二进制文件",
            });
            continue;
        }
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                report.skipped.push(SkippedFile {
                    path: file.relative_path.clone(),
                    reason: "非 UTF-8 文件",
                });
                continue;
            }
        };

        for (index, line) in text.lines().enumerate() {
            if line.contains(needle) {
                report.matches.push(ContentMatch {
                    path: file.relative_path.clone(),
                    line: index + 1,
                    text: line.to_owned(),
                });
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AnalysisState;

    fn entry(path: &str) -> FileEntry {
        FileEntry {
            relative_path: path.into(),
            name: path.into(),
            extension: None,
            size: 0,
            modified_ms: 0,
        }
    }

    #[test]
    fn reports_line_numbers_and_skips_binary_or_non_utf8() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("a.txt"),
            "第一行\nneedles here\nneedle again\n",
        )
        .unwrap();
        fs::write(temp.path().join("binary.dat"), b"abc\0needle").unwrap();
        fs::write(temp.path().join("invalid.txt"), [0xff, 0xfe]).unwrap();
        let files = vec![entry("a.txt"), entry("binary.dat"), entry("invalid.txt")];

        let report = search_content(temp.path(), &files, "needle");
        assert_eq!(report.matches.len(), 2);
        assert_eq!(report.matches[0].line, 2);
        assert_eq!(report.matches[1].line, 3);
        assert_eq!(report.skipped.len(), 2);
        assert!(report.errors.is_empty());
    }

    #[test]
    fn confirmed_search_ignores_pending_records() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("ok.txt"), b"needle\n").unwrap();
        fs::write(temp.path().join("pending.txt"), b"needle\n").unwrap();
        let mut pending = IndexRecord::confirmed(entry("pending.txt"));
        pending.state = RecordState::Pending;
        pending.analysis = AnalysisState::Incomplete;
        let records = vec![IndexRecord::confirmed(entry("ok.txt")), pending];

        let report = search_confirmed(temp.path(), &records, "needle");
        assert_eq!(report.matches.len(), 1);
        assert_eq!(report.matches[0].path, "ok.txt");
    }
}
