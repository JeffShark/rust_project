use crate::model::{ErrorRecord, FileEntry};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

#[derive(Debug)]
pub struct SizeGroup<'a> {
    pub size: u64,
    pub files: Vec<&'a FileEntry>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub size: u64,
    pub paths: Vec<String>,
    pub savings_bytes: u128,
}

#[derive(Debug, Default)]
pub struct DuplicateReport {
    pub groups: Vec<DuplicateGroup>,
    pub total_savings_bytes: u128,
    pub errors: Vec<ErrorRecord>,
}

/// M2：只按大小寻找候选，不读取内容，也绝不把候选直接称为重复文件。
/// BTreeMap 保证组间按大小升序；组内再按相对路径升序。
pub fn size_candidates(files: &[FileEntry]) -> Vec<SizeGroup<'_>> {
    let mut by_size: BTreeMap<u64, Vec<&FileEntry>> = BTreeMap::new();
    for file in files {
        by_size.entry(file.size).or_default().push(file);
    }

    by_size
        .into_iter()
        .filter_map(|(size, mut files)| {
            if files.len() < 2 {
                return None;
            }
            files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            Some(SizeGroup { size, files })
        })
        .collect()
}

/// 大小候选 -> 流式 SHA-256 -> 相同摘要候选逐字节核验。
pub fn analyze(root: &Path, files: &[FileEntry]) -> DuplicateReport {
    let mut report = DuplicateReport::default();

    for size_group in size_candidates(files) {
        let mut by_hash: BTreeMap<String, Vec<&FileEntry>> = BTreeMap::new();
        for file in size_group.files {
            match hash_file(root, file) {
                Ok(hash) => by_hash.entry(hash).or_default().push(file),
                Err(error) => report.errors.push(ErrorRecord {
                    path: file.relative_path.clone(),
                    message: error.to_string(),
                }),
            }
        }

        for candidates in by_hash.into_values() {
            report.groups.extend(confirm_group(root, &candidates, &mut report));
        }
    }

    report.groups.sort_by(|a, b| a.paths[0].cmp(&b.paths[0]));
    report.total_savings_bytes = report.groups.iter().map(|group| group.savings_bytes).sum();
    report
}

fn hash_file(root: &Path, entry: &FileEntry) -> io::Result<String> {
    let mut file = File::open(root.join(&entry.relative_path))?;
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

/// 将同一个摘要桶拆成真正的内容相等组，可单独测试“摘要相同但内容不同”的防御逻辑。
fn confirm_group(
    root: &Path,
    candidates: &[&FileEntry],
    report: &mut DuplicateReport,
) -> Vec<DuplicateGroup> {
    let mut verified: Vec<Vec<&FileEntry>> = Vec::new();

    for candidate in candidates {
        let mut matched = false;
        let mut failed = false;
        for group in &mut verified {
            match files_equal(root, group[0], candidate) {
                Ok(true) => {
                    group.push(candidate);
                    matched = true;
                    break;
                }
                Ok(false) => {}
                Err(error) => {
                    report.errors.push(ErrorRecord {
                        path: candidate.relative_path.clone(),
                        message: format!("逐字节核验失败: {error}"),
                    });
                    failed = true;
                    break;
                }
            }
        }
        if !failed && !matched {
            verified.push(vec![candidate]);
        }
    }

    verified
        .into_iter()
        .filter(|group| group.len() >= 2)
        .map(|mut group| {
            group.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            let size = group[0].size;
            let savings_bytes = u128::from(size) * (group.len() as u128 - 1);
            DuplicateGroup {
                size,
                paths: group
                    .iter()
                    .map(|file| file.relative_path.clone())
                    .collect(),
                savings_bytes,
            }
        })
        .collect()
}

/// 使用 BufReader 的可变长缓冲区比较，避免两次 read 返回不同长度时误判。
fn files_equal(root: &Path, left: &FileEntry, right: &FileEntry) -> io::Result<bool> {
    let mut left = BufReader::with_capacity(
        64 * 1024,
        File::open(root.join(&left.relative_path))?,
    );
    let mut right = BufReader::with_capacity(
        64 * 1024,
        File::open(root.join(&right.relative_path))?,
    );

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn entry(path: &str, size: u64) -> FileEntry {
        FileEntry {
            relative_path: path.into(),
            name: path.into(),
            extension: None,
            size,
            modified_ms: 0,
        }
    }

    #[test]
    fn m2_groups_candidates_by_size_with_stable_order() {
        let files = vec![
            entry("z.txt", 2),
            entry("b.txt", 1),
            entry("a.txt", 2),
            entry("c.txt", 2),
            entry("single.txt", 9),
        ];

        let groups = size_candidates(&files);
        assert_eq!(groups.len(), 1); // 大小为 1 的文件只有一个，不是候选组。
        assert_eq!(groups[0].size, 2);
        let paths: Vec<_> = groups[0]
            .files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();
        assert_eq!(paths, ["a.txt", "c.txt", "z.txt"]);
    }

    #[test]
    fn m2_sorts_groups_by_size() {
        let files = vec![
            entry("a", 5),
            entry("b", 5),
            entry("c", 1),
            entry("d", 1),
        ];
        let sizes: Vec<_> = size_candidates(&files)
            .iter()
            .map(|group| group.size)
            .collect();
        assert_eq!(sizes, [1, 5]);
    }

    #[test]
    fn confirms_content_and_calculates_savings() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a"), b"same").unwrap();
        fs::write(temp.path().join("b"), b"same").unwrap();
        fs::write(temp.path().join("c"), b"diff").unwrap();
        fs::write(temp.path().join("d"), b"same").unwrap();
        let files = vec![entry("a", 4), entry("b", 4), entry("c", 4), entry("d", 4)];

        let report = analyze(temp.path(), &files);
        assert_eq!(report.groups.len(), 1);
        assert_eq!(report.groups[0].paths, ["a", "b", "d"]);
        assert_eq!(report.groups[0].savings_bytes, 8);
        assert_eq!(report.total_savings_bytes, 8);
    }

    #[test]
    fn same_hash_bucket_still_requires_byte_equality() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a"), b"aaaa").unwrap();
        fs::write(temp.path().join("b"), b"bbbb").unwrap();
        fs::write(temp.path().join("c"), b"aaaa").unwrap();
        let a = entry("a", 4);
        let b = entry("b", 4);
        let c = entry("c", 4);
        let mut report = DuplicateReport::default();

        // 人工放进同一摘要桶，模拟极小概率碰撞；核验后 b 必须被排除。
        let groups = confirm_group(temp.path(), &[&b, &a, &c], &mut report);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].paths, ["a", "c"]);
    }
}
