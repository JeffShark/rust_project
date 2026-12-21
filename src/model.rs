use serde::{Deserialize, Serialize};

/// 一个普通文件的索引记录。相对路径统一使用 `/`，便于跨平台比较和排序。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub relative_path: String,
    pub name: String,
    /// 不含点的扩展名；没有扩展名时为 `None`。
    pub extension: Option<String>,
    pub size: u64,
    /// 距 Unix 纪元的毫秒数，避免引入额外日期依赖。
    pub modified_ms: u64,
}

/// 记录在本次扫描中的确认状态。
/// - `Confirmed`：本次扫描确认存在（所在目录成功枚举，且元数据读取成功）。
/// - `Pending`：待核验。子目录枚举失败或文件读取失败时保留旧记录，但不参与确认统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecordState {
    #[default]
    Confirmed,
    Pending,
}

/// 内容分析（摘要）状态。
/// - `NotAnalyzed`：尚未分析，等待本次计算。
/// - `Complete`：摘要计算完成，且读取前后的元数据一致（或重试一次后一致）。
/// - `Incomplete`：读取失败，或分析期间元数据变化且重试后仍未稳定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisState {
    #[default]
    NotAnalyzed,
    Complete,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorRecord {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct ScanReport {
    pub success: usize,
    pub skipped: usize,
    pub errors: Vec<ErrorRecord>,
}

impl ScanReport {
    pub fn failed(&self) -> usize {
        self.errors.len()
    }
}

#[derive(Debug, Default)]
pub struct UpdateReport {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
    /// 本次保留但未确认的旧记录（待核验）。
    pub pending: Vec<String>,
}
