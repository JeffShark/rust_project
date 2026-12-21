use crate::analysis::{AnalysisMetrics, OpenTracker, files_equal, hash_records};
use crate::index::IndexRecord;
use crate::model::{AnalysisState, ErrorRecord, FileEntry, RecordState};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::AtomicUsize;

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
    pub metrics: AnalysisMetrics,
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

/// 第二阶段重复分析：
/// 1. 只对本次确认存在的记录，用受控并发计算流式 SHA-256（元数据变化最多重试一次）；
/// 2. 按 (大小, 摘要) 分桶缩小候选范围；
/// 3. 同一摘要桶内的候选仍需逐字节核验，不能仅凭摘要相同确认重复；
/// 4. 待核验记录与未完成分析的记录不进入重复组和空间统计。
pub fn analyze(root: &Path, records: &mut [IndexRecord], jobs: usize) -> DuplicateReport {
    let targets: Vec<usize> = records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.state == RecordState::Confirmed)
        .map(|(index, _)| index)
        .collect();

    // 每次分析都基于本次读取重新计算摘要，历史摘要不能直接当作本次结果。
    for &index in &targets {
        records[index].digest = None;
        records[index].analysis = AnalysisState::NotAnalyzed;
        records[index].error = None;
    }

    let (mut metrics, mut errors) = hash_records(root, records, &targets, jobs);

    let mut buckets: BTreeMap<(u64, String), Vec<&IndexRecord>> = BTreeMap::new();
    for record in records.iter() {
        if record.is_duplicate_ready() {
            if let Some(digest) = &record.digest {
                buckets
                    .entry((record.entry.size, digest.clone()))
                    .or_default()
                    .push(record);
            }
        }
    }

    let verify_current = AtomicUsize::new(0);
    let verify_peak = AtomicUsize::new(0);
    let tracker = OpenTracker::new(&verify_current, &verify_peak);
    let mut groups = Vec::new();
    for (_key, candidates) in buckets {
        if candidates.len() < 2 {
            continue;
        }
        groups.extend(confirm_bucket(root, &candidates, &tracker, &mut errors));
    }

    // 逐字节核验阶段最多同时打开两个文件，与摘要阶段不重叠，取两者的较大值。
    metrics.open_files_peak = metrics
        .open_files_peak
        .max(verify_peak.load(std::sync::atomic::Ordering::SeqCst));

    groups.sort_by(|a, b| a.paths[0].cmp(&b.paths[0]));
    errors.sort_by(|a, b| a.path.cmp(&b.path).then(a.message.cmp(&b.message)));
    let total_savings_bytes = groups.iter().map(|group| group.savings_bytes).sum();

    DuplicateReport {
        groups,
        total_savings_bytes,
        errors,
        metrics,
    }
}

/// 将同一个摘要桶拆成真正内容相等的组：逐字节核验。
fn confirm_bucket(
    root: &Path,
    candidates: &[&IndexRecord],
    tracker: &OpenTracker<'_>,
    errors: &mut Vec<ErrorRecord>,
) -> Vec<DuplicateGroup> {
    let mut sorted: Vec<&IndexRecord> = candidates.to_vec();
    sorted.sort_by(|a, b| a.entry.relative_path.cmp(&b.entry.relative_path));

    let mut verified: Vec<Vec<&IndexRecord>> = Vec::new();
    for candidate in sorted {
        let mut matched = false;
        let mut failed = false;
        for group in &mut verified {
            let left = &group[0].entry.relative_path;
            let right = &candidate.entry.relative_path;
            match files_equal(root, left, right, tracker) {
                Ok(true) => {
                    group.push(candidate);
                    matched = true;
                    break;
                }
                Ok(false) => {}
                Err(error) => {
                    errors.push(ErrorRecord {
                        path: candidate.entry.relative_path.clone(),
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
            group.sort_by(|a, b| a.entry.relative_path.cmp(&b.entry.relative_path));
            let size = group[0].entry.size;
            let savings_bytes = u128::from(size) * (group.len() as u128 - 1);
            DuplicateGroup {
                size,
                paths: group
                    .iter()
                    .map(|record| record.entry.relative_path.clone())
                    .collect(),
                savings_bytes,
            }
        })
        .collect()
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

    fn record_from_disk(root: &Path, path: &str) -> IndexRecord {
        let metadata = fs::metadata(root.join(path)).unwrap();
        let modified_ms = metadata
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        IndexRecord::confirmed(FileEntry {
            relative_path: path.into(),
            name: path.into(),
            extension: None,
            size: metadata.len(),
            modified_ms,
        })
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
        let files = vec![entry("a", 5), entry("b", 5), entry("c", 1), entry("d", 1)];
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
        let mut records = vec![
            record_from_disk(temp.path(), "a"),
            record_from_disk(temp.path(), "b"),
            record_from_disk(temp.path(), "c"),
            record_from_disk(temp.path(), "d"),
        ];

        let report = analyze(temp.path(), &mut records, 1);
        assert_eq!(report.groups.len(), 1);
        assert_eq!(report.groups[0].paths, ["a", "b", "d"]);
        assert_eq!(report.groups[0].savings_bytes, 8);
        assert_eq!(report.total_savings_bytes, 8);
        assert_eq!(report.metrics.open_files_peak, 2);
    }

    #[test]
    fn same_hash_bucket_still_requires_byte_equality() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a"), b"aaaa").unwrap();
        fs::write(temp.path().join("b"), b"bbbb").unwrap();
        fs::write(temp.path().join("c"), b"aaaa").unwrap();
        let mut a = record_from_disk(temp.path(), "a");
        let mut b = record_from_disk(temp.path(), "b");
        let mut c = record_from_disk(temp.path(), "c");
        // 人工放进同一摘要桶，模拟极小概率碰撞；核验后 b 必须被排除。
        for record in [&mut a, &mut b, &mut c] {
            record.digest = Some("same-fake-digest".into());
            record.analysis = AnalysisState::Complete;
        }
        let current = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let tracker = OpenTracker::new(&current, &peak);
        let mut errors = Vec::new();
        let groups = confirm_bucket(temp.path(), &[&b, &a, &c], &tracker, &mut errors);
        assert!(errors.is_empty());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].paths, ["a", "c"]);
        assert_eq!(peak.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn pending_and_incomplete_records_are_excluded() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a"), b"same").unwrap();
        fs::write(temp.path().join("b"), b"same").unwrap();
        fs::write(temp.path().join("c"), b"same").unwrap();
        let mut records = vec![
            record_from_disk(temp.path(), "a"),
            record_from_disk(temp.path(), "b"),
            record_from_disk(temp.path(), "c"),
        ];
        records[1].state = RecordState::Pending;
        let report = analyze(temp.path(), &mut records, 2);
        // b 是待核验记录，不重新分析、不进入重复组；只剩 a/c 一组。
        assert_eq!(report.groups.len(), 1);
        assert_eq!(report.groups[0].paths, ["a", "c"]);
        assert_eq!(records[1].state, RecordState::Pending);
    }

    #[test]
    fn jobs_values_give_identical_groups_and_metrics_within_bounds() {
        let temp = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c", "d", "e"] {
            let content = match name {
                "a" | "c" => vec![7_u8; 70_000],
                "b" | "d" => vec![8_u8; 70_000],
                _ => vec![9_u8; 70_000],
            };
            fs::write(temp.path().join(name), content).unwrap();
        }
        let base: Vec<IndexRecord> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|name| record_from_disk(temp.path(), name))
            .collect();

        let mut reference: Option<Vec<(u64, Vec<String>)>> = None;
        for jobs in [1, 2, 4] {
            let mut records = base.clone();
            let report = analyze(temp.path(), &mut records, jobs);
            let groups: Vec<(u64, Vec<String>)> = report
                .groups
                .iter()
                .map(|group| (group.size, group.paths.clone()))
                .collect();
            match &reference {
                None => reference = Some(groups),
                Some(expected) => assert_eq!(&groups, expected),
            }
            assert_eq!(report.total_savings_bytes, 140_000);
            assert_eq!(report.metrics.workers, jobs);
            assert!(report.metrics.queue_peak <= crate::analysis::QUEUE_CAPACITY);
            assert!(report.metrics.open_files_peak <= jobs.max(2));
        }
    }
}
