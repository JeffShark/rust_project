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
}
