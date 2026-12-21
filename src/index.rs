use crate::model::{AnalysisState, ErrorRecord, FileEntry, RecordState, UpdateReport};
use crate::scanner::ScanOutcome;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

/// 当前索引格式版本。V0 索引为版本 1，第二阶段升级为版本 2。
pub const INDEX_VERSION: u32 = 2;
pub const V0_INDEX_VERSION: u32 = 1;

/// 索引中的一条记录：文件元数据 + 确认状态 + 内容分析结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexRecord {
    pub entry: FileEntry,
    #[serde(default)]
    pub state: RecordState,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub analysis: AnalysisState,
    #[serde(default)]
    pub error: Option<String>,
}

impl IndexRecord {
    pub fn confirmed(entry: FileEntry) -> Self {
        Self {
            entry,
            state: RecordState::Confirmed,
            digest: None,
            analysis: AnalysisState::NotAnalyzed,
            error: None,
        }
    }

    pub fn is_confirmed(&self) -> bool {
        self.state == RecordState::Confirmed
    }

    pub fn is_pending(&self) -> bool {
        self.state == RecordState::Pending
    }

    /// 是否可以参与“确认重复组”：必须本次确认存在且摘要分析完成。
    pub fn is_duplicate_ready(&self) -> bool {
        self.state == RecordState::Confirmed
            && self.analysis == AnalysisState::Complete
            && self.digest.is_some()
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Index {
    pub version: u32,
    pub root: PathBuf,
    pub files: Vec<IndexRecord>,
}

/// V0 索引的磁盘格式（版本 1），只用来读取并升级。
#[derive(Debug, Deserialize)]
struct IndexV1 {
    version: u32,
    root: PathBuf,
    files: Vec<FileEntry>,
}

impl Index {
    pub fn new(root: PathBuf, mut files: Vec<IndexRecord>) -> Self {
        files.sort_by(|a, b| a.entry.relative_path.cmp(&b.entry.relative_path));
        Self {
            version: INDEX_VERSION,
            root,
            files,
        }
    }

    /// 读取索引：支持版本 1（V0，自动升级为版本 2）和版本 2。
    /// JSON 损坏、缺少版本或版本未知时返回明确错误，不会当作空索引处理。
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| invalid_data(format!("索引文件损坏，无法解析 JSON: {error}")))?;
        let version = value
            .get("version")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid_data("索引文件损坏：缺少有效的 version 字段"))?;

        match version {
            v if v == u64::from(V0_INDEX_VERSION) => {
                let old: IndexV1 = serde_json::from_value(value)
                    .map_err(|error| invalid_data(format!("V0 索引内容损坏: {error}")))?;
                if old.version != V0_INDEX_VERSION {
                    return Err(invalid_data(format!(
                        "不支持的索引版本: {}（当前支持版本 1 和 {INDEX_VERSION}）",
                        old.version
                    )));
                }
                // V0 没有摘要与状态字段：升级为当前格式，全部记为确认存在、待分析。
                let files = old
                    .files
                    .into_iter()
                    .map(|entry| IndexRecord {
                        entry,
                        state: RecordState::Confirmed,
                        digest: None,
                        analysis: AnalysisState::NotAnalyzed,
                        error: None,
                    })
                    .collect();
                Ok(Index::new(old.root, files))
            }
            v if v == u64::from(INDEX_VERSION) => {
                let index: Index = serde_json::from_value(value)
                    .map_err(|error| invalid_data(format!("索引内容损坏: {error}")))?;
                Ok(index)
            }
            other => Err(invalid_data(format!(
                "不支持的索引版本: {other}（当前支持版本 1 和 {INDEX_VERSION}）"
            ))),
        }
    }

    pub fn load_if_exists(path: &Path) -> io::Result<Option<Self>> {
        match Self::load(path) {
            Ok(index) => Ok(Some(index)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// 可靠提交：同目录写临时文件 → flush → sync_all → 回读校验可加载 → 原子替换。
    /// 替换前任一环节失败都会删除临时文件，原索引保持不变。
    pub fn save_atomic(&self, path: &Path) -> io::Result<()> {
        let file_name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "索引路径必须包含文件名"))?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        // 临时文件名固定前缀 + 进程号；即使上次异常退出遗留，也不会被当作索引加载。
        let mut temp_name = file_name.to_os_string();
        temp_name.push(format!(".tmp.{}", std::process::id()));
        let temp_path = parent.join(temp_name);

        let result = (|| -> io::Result<()> {
            let file = File::create(&temp_path)?;
            let mut writer = BufWriter::new(file);
            serde_json::to_writer_pretty(&mut writer, self).map_err(io::Error::other)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
            let file = writer.into_inner().map_err(|error| error.into_error())?;
            file.sync_all()?;
            drop(file);

            // 可加载性检查：临时文件必须能按当前格式读回且内容规模一致。
            let verified = Index::load(&temp_path)?;
            if verified.root != self.root || verified.files.len() != self.files.len() {
                return Err(invalid_data("临时索引回读校验不一致"));
            }
            drop(verified);

            // 同目录替换：Windows 上为 MoveFileEx(MOVEFILE_REPLACE_EXISTING)，Unix 上为 rename。
            fs::rename(&temp_path, path)?;

            // Unix 上再同步目录项；Windows 不支持对目录句柄 sync_all，跳过。
            #[cfg(unix)]
            {
                if let Ok(directory) = File::open(parent) {
                    let _ = directory.sync_all();
                }
            }
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        result
    }

    /// 便于测试与统计：本次确认存在的记录。
    pub fn confirmed_records(&self) -> impl Iterator<Item = &IndexRecord> {
        self.files.iter().filter(|record| record.is_confirmed())
    }

    /// 待核验记录。
    pub fn pending_records(&self) -> impl Iterator<Item = &IndexRecord> {
        self.files.iter().filter(|record| record.is_pending())
    }
}

/// 把本次扫描结果与旧索引合并，生成新索引并标记需要内容分析的记录下标。
///
/// 规则：
/// - 本次成功扫描到的文件记为 `Confirmed`；元数据未变且上次分析完成的旧摘要可复用。
/// - 旧记录不在本次结果中时：
///   - 若路径在本次读取失败列表中，保留旧记录为 `Pending`，清空旧摘要并记录错误；
///   - 若路径位于枚举失败的子目录下，保留旧记录为 `Pending`；
///   - 否则只有相关目录成功枚举、确认路径不存在，才记为 `Deleted`（从新索引移除）。
pub fn merge_scan(
    root: PathBuf,
    old: Option<&Index>,
    outcome: &ScanOutcome,
) -> (Index, UpdateReport, Vec<usize>) {
    let mut report = UpdateReport::default();
    let old_by_path: BTreeMap<&str, &IndexRecord> = old
        .map(|index| {
            index
                .files
                .iter()
                .map(|record| (record.entry.relative_path.as_str(), record))
                .collect()
        })
        .unwrap_or_default();
    let failed_files: BTreeMap<&str, &ErrorRecord> = outcome
        .failed_files
        .iter()
        .map(|error| (error.path.as_str(), error))
        .collect();

    let mut records: Vec<IndexRecord> = Vec::with_capacity(outcome.files.len());
    let mut seen = std::collections::BTreeSet::new();

    for entry in &outcome.files {
        let path = entry.relative_path.as_str();
        seen.insert(path.to_owned());
        let mut record = IndexRecord::confirmed(entry.clone());
        match old_by_path.get(path) {
            None => {
                report.added.push(path.to_owned());
            }
            Some(previous) => {
                if previous.entry != *entry {
                    report.modified.push(path.to_owned());
                }
                // 只有上次也是确认存在、分析完成且大小/修改时间均未变时，才复用旧摘要。
                if previous.state == RecordState::Confirmed
                    && previous.analysis == AnalysisState::Complete
                    && previous.digest.is_some()
                    && previous.entry.size == entry.size
                    && previous.entry.modified_ms == entry.modified_ms
                {
                    record.digest = previous.digest.clone();
                    record.analysis = AnalysisState::Complete;
                }
            }
        }
        records.push(record);
    }

    if let Some(old) = old {
        for previous in &old.files {
            let path = previous.entry.relative_path.as_str();
            if seen.contains(path) {
                continue;
            }
            if let Some(error) = failed_files.get(path) {
                // 文件存在于目录项中但元数据读取失败：旧摘要不再可信，转待核验。
                let mut record = previous.clone();
                record.state = RecordState::Pending;
                record.analysis = AnalysisState::Incomplete;
                record.digest = None;
                record.error = Some(format!("本次读取失败: {}", error.message));
                report.pending.push(path.to_owned());
                records.push(record);
            } else if outcome
                .failed_dirs
                .iter()
                .any(|directory| path_is_under(path, directory))
            {
                // 子目录未能枚举：无法确认文件是否还在，保留旧记录待核验。
                let mut record = previous.clone();
                record.state = RecordState::Pending;
                record.error = Some("所在目录本次未能成功枚举，保留旧记录待核验".to_owned());
                report.pending.push(path.to_owned());
                records.push(record);
            } else {
                // 相关目录均已成功枚举且路径不存在，才是真正的确认删除。
                report.deleted.push(path.to_owned());
            }
        }
    }

    records.sort_by(|a, b| a.entry.relative_path.cmp(&b.entry.relative_path));
    report.added.sort();
    report.modified.sort();
    report.deleted.sort();
    // 待核验列表按路径排序
    report.pending.clear();
    report.pending = records
        .iter()
        .filter(|record| record.is_pending())
        .map(|record| record.entry.relative_path.clone())
        .collect();

    // 需要本次计算摘要的记录：确认存在且尚未完成分析。
    let analysis_targets = records
        .iter()
        .enumerate()
        .filter(|(_, record)| {
            record.is_confirmed() && record.analysis == AnalysisState::NotAnalyzed
        })
        .map(|(index, _)| index)
        .collect();

    (Index::new(root, records), report, analysis_targets)
}

/// 判断相对路径是否位于给定子目录之下（目录本身传空串时视为根目录）。
fn path_is_under(path: &str, directory: &str) -> bool {
    if directory.is_empty() {
        return true;
    }
    path.strip_prefix(directory)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ErrorRecord, ScanReport};

    fn entry(path: &str, size: u64, modified_ms: u64) -> FileEntry {
        FileEntry {
            relative_path: path.into(),
            name: path.into(),
            extension: None,
            size,
            modified_ms,
        }
    }

    fn outcome(files: Vec<FileEntry>) -> ScanOutcome {
        let report = ScanReport {
            success: files.len(),
            skipped: 0,
            errors: Vec::new(),
        };
        ScanOutcome {
            files,
            report,
            failed_dirs: Vec::new(),
            failed_files: Vec::new(),
        }
    }

    #[test]
    fn detects_added_modified_and_deleted() {
        let old = Index::new(
            "root".into(),
            vec![
                IndexRecord::confirmed(entry("same", 1, 1)),
                IndexRecord::confirmed(entry("changed", 1, 1)),
                IndexRecord::confirmed(entry("gone", 1, 1)),
            ],
        );
        let scan = outcome(vec![
            entry("same", 1, 1),
            entry("changed", 2, 1),
            entry("new", 1, 1),
        ]);

        let (_index, report, _) = merge_scan("root".into(), Some(&old), &scan);
        assert_eq!(report.added, ["new"]);
        assert_eq!(report.modified, ["changed"]);
        assert_eq!(report.deleted, ["gone"]);
        assert!(report.pending.is_empty());
    }

    #[test]
    fn failed_subdirectory_keeps_old_records_pending() {
        let old = Index::new(
            "root".into(),
            vec![
                IndexRecord::confirmed(entry("a.txt", 1, 1)),
                IndexRecord::confirmed(entry("locked/b.txt", 2, 2)),
                IndexRecord::confirmed(entry("sub-similar/c.txt", 3, 3)),
            ],
        );
        let mut scan = outcome(vec![entry("a.txt", 1, 1)]);
        scan.failed_dirs = vec!["locked".into()];
        scan.report.errors.push(ErrorRecord {
            path: "locked".into(),
            message: "拒绝访问".into(),
        });

        let (index, report, _) = merge_scan("root".into(), Some(&old), &scan);
        assert_eq!(report.deleted, ["sub-similar/c.txt"]);
        assert_eq!(report.pending, ["locked/b.txt"]);
        let locked = index
            .files
            .iter()
            .find(|record| record.entry.relative_path == "locked/b.txt")
            .unwrap();
        assert!(locked.is_pending());
        assert!(locked.error.is_some());
    }

    #[test]
    fn failed_file_read_drops_old_digest_and_marks_pending() {
        let mut old_record = IndexRecord::confirmed(entry("locked.txt", 4, 4));
        old_record.digest = Some("old-digest".into());
        old_record.analysis = AnalysisState::Complete;
        let old = Index::new("root".into(), vec![old_record]);
        let mut scan = outcome(Vec::new());
        scan.failed_files.push(ErrorRecord {
            path: "locked.txt".into(),
            message: "拒绝访问".into(),
        });

        let (index, report, _) = merge_scan("root".into(), Some(&old), &scan);
        assert_eq!(report.pending, ["locked.txt"]);
        let record = &index.files[0];
        assert!(record.is_pending());
        assert_eq!(record.digest, None);
        assert_eq!(record.analysis, AnalysisState::Incomplete);
        assert!(!record.is_duplicate_ready());
    }

    #[test]
    fn reuses_digest_only_when_metadata_unchanged() {
        let mut old_record = IndexRecord::confirmed(entry("a.txt", 3, 10));
        old_record.digest = Some("abc".into());
        old_record.analysis = AnalysisState::Complete;
        let old = Index::new("root".into(), vec![old_record]);

        let scan = outcome(vec![entry("a.txt", 3, 10), entry("b.txt", 5, 10)]);
        let (index, _report, targets) = merge_scan("root".into(), Some(&old), &scan);
        let a = index
            .files
            .iter()
            .find(|record| record.entry.relative_path == "a.txt")
            .unwrap();
        assert_eq!(a.digest.as_deref(), Some("abc"));
        assert_eq!(a.analysis, AnalysisState::Complete);
        // 只有新文件 b.txt 需要计算摘要
        assert_eq!(targets.len(), 1);
        assert_eq!(index.files[targets[0]].entry.relative_path, "b.txt");
    }

    #[test]
    fn saves_atomically_and_replaces_old_index() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("index.json");
        let first = Index::new("root".into(), vec![IndexRecord::confirmed(entry("a.txt", 3, 10))]);
        let second = Index::new(
            "root".into(),
            vec![
                IndexRecord::confirmed(entry("a.txt", 3, 10)),
                IndexRecord::confirmed(entry("b.txt", 4, 11)),
            ],
        );
        first.save_atomic(&path).unwrap();
        second.save_atomic(&path).unwrap();

        let loaded = Index::load(&path).unwrap();
        assert_eq!(loaded.root, PathBuf::from("root"));
        assert_eq!(loaded.files.len(), 2);
        // 没有遗留临时文件
        let leftovers: Vec<_> = fs::read_dir(temp.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|item| item.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn loads_v0_index_and_upgrades_to_current_version() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("v0-index.json");
        let v0 = serde_json::json!({
            "version": 1,
            "root": "root",
            "files": [
                {"relative_path":"a.txt","name":"a.txt","extension":"txt","size":3,"modified_ms":10}
            ]
        });
        fs::write(&path, serde_json::to_vec_pretty(&v0).unwrap()).unwrap();

        let index = Index::load(&path).unwrap();
        assert_eq!(index.version, INDEX_VERSION);
        assert_eq!(index.files.len(), 1);
        assert_eq!(index.files[0].state, RecordState::Confirmed);
        assert_eq!(index.files[0].analysis, AnalysisState::NotAnalyzed);
        assert_eq!(index.files[0].digest, None);
    }

    #[test]
    fn rejects_corrupt_or_unknown_version_index() {
        let temp = tempfile::tempdir().unwrap();
        let corrupt = temp.path().join("corrupt.json");
        fs::write(&corrupt, b"{ not json").unwrap();
        let error = Index::load(&corrupt).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);

        let unknown = temp.path().join("unknown.json");
        fs::write(&unknown, br#"{"version":99,"root":"root","files":[]}"#).unwrap();
        let error = Index::load(&unknown).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("99"));
    }
}
