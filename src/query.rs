use crate::index::IndexRecord;
use crate::model::{FileEntry, RecordState};

/// M1：四类可选查询条件，全部满足时才返回。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Query {
    pub name: Option<String>,
    pub extension: Option<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
}

impl Query {
    pub fn validate(&self) -> Result<(), String> {
        if self
            .extension
            .as_deref()
            .is_some_and(|extension| extension.contains('.'))
        {
            return Err("扩展名不含点，例如使用 rs 而不是 .rs".into());
        }
        if let (Some(min), Some(max)) = (self.min_size, self.max_size) {
            if min > max {
                return Err("最小大小不能大于最大大小".into());
            }
        }
        Ok(())
    }

    fn matches(&self, file: &FileEntry) -> bool {
        self.name
            .as_deref()
            .is_none_or(|name| file.name.contains(name))
            && self
                .extension
                .as_deref()
                .is_none_or(|extension| file.extension.as_deref() == Some(extension))
            && self.min_size.is_none_or(|min| file.size >= min)
            && self.max_size.is_none_or(|max| file.size <= max)
    }
}

/// 返回原切片中记录的引用，不复制文件记录，也不改变输入顺序。
pub fn search<'a>(files: &'a [FileEntry], query: &Query) -> Vec<&'a FileEntry> {
    let mut matched: Vec<_> = files
        .iter()
        .filter(|file| query.matches(file))
        .collect();
    matched.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    matched
}

/// 第二阶段查询：直接借用索引记录完成筛选和排序，不复制整份索引。
/// 只返回本次确认存在（Confirmed）的记录；待核验记录由调用方单独展示。
/// 排序只调整引用列表的顺序，不会改变索引中原有的记录顺序。
pub fn search_records<'a>(records: &'a [IndexRecord], query: &Query) -> Vec<&'a IndexRecord> {
    let mut matched: Vec<&IndexRecord> = records
        .iter()
        .filter(|record| record.state == RecordState::Confirmed && query.matches(&record.entry))
        .collect();
    matched.sort_by(|a, b| a.entry.relative_path.cmp(&b.entry.relative_path));
    matched
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AnalysisState;

    fn entry(path: &str, name: &str, extension: Option<&str>, size: u64) -> FileEntry {
        FileEntry {
            relative_path: path.into(),
            name: name.into(),
            extension: extension.map(str::to_owned),
            size,
            modified_ms: 0,
        }
    }

    #[test]
    fn m1_combines_conditions_and_keeps_input_unchanged() {
        let files = vec![
            entry("z.rs", "main.rs", Some("rs"), 10),
            entry("a.txt", "main.txt", Some("txt"), 10),
            entry("b.rs", "Main.rs", Some("rs"), 10),
            entry("c.rs", "main.rs", Some("RS"), 10),
            entry("d.rs", "main.rs", Some("rs"), 9),
            entry("e.rs", "main.rs", Some("rs"), 11),
        ];
        let original = files.clone();
        let query = Query {
            name: Some("main".into()),
            extension: Some("rs".into()),
            min_size: Some(10),
            max_size: Some(10),
        };

        let result = search(&files, &query);
        let paths: Vec<_> = result
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();

        assert_eq!(paths, ["z.rs"]); // 大小边界包含，名称和扩展名区分大小写。
        assert_eq!(files, original);
    }

    #[test]
    fn m1_sorts_by_relative_path() {
        let files = vec![
            entry("z/a.txt", "a.txt", Some("txt"), 1),
            entry("a/z.txt", "z.txt", Some("txt"), 1),
        ];
        let result = search(&files, &Query::default());
        assert_eq!(result[0].relative_path, "a/z.txt");
        assert_eq!(result[1].relative_path, "z/a.txt");
    }

    #[test]
    fn rejects_invalid_size_range_and_dotted_extension() {
        let query = Query {
            min_size: Some(2),
            max_size: Some(1),
            ..Query::default()
        };
        assert!(query.validate().is_err());
        let query = Query {
            extension: Some(".rs".into()),
            ..Query::default()
        };
        assert!(query.validate().is_err());
    }

    #[test]
    fn borrowed_query_skips_pending_and_does_not_reorder_index() {
        let mut pending = IndexRecord::confirmed(entry("a.txt", "a.txt", Some("txt"), 10));
        pending.state = RecordState::Pending;
        pending.analysis = AnalysisState::Incomplete;
        let records = vec![
            IndexRecord::confirmed(entry("z.txt", "z.txt", Some("txt"), 10)),
            pending,
            IndexRecord::confirmed(entry("b.txt", "b.txt", Some("txt"), 10)),
        ];
        let original_paths: Vec<_> = records
            .iter()
            .map(|record| record.entry.relative_path.clone())
            .collect();

        let matched = search_records(&records, &Query::default());
        let paths: Vec<_> = matched
            .iter()
            .map(|record| record.entry.relative_path.as_str())
            .collect();
        assert_eq!(paths, ["b.txt", "z.txt"]);
        // 返回的是对原索引记录的引用
        assert!(std::ptr::eq(matched[0], &records[2]));
        // 原索引顺序未被排序改变
        let after_paths: Vec<_> = records
            .iter()
            .map(|record| record.entry.relative_path.clone())
            .collect();
        assert_eq!(after_paths, original_paths);
    }
}
