use crate::model::FileEntry;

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
}

/// 返回原切片中记录的引用，不复制文件记录，也不改变输入顺序。
pub fn search<'a>(files: &'a [FileEntry], query: &Query) -> Vec<&'a FileEntry> {
    let mut matched: Vec<_> = files
        .iter()
        .filter(|file| {
            query
                .name
                .as_deref()
                .is_none_or(|name| file.name.contains(name))
                && query
                    .extension
                    .as_deref()
                    .is_none_or(|extension| file.extension.as_deref() == Some(extension))
                && query.min_size.is_none_or(|min| file.size >= min)
                && query.max_size.is_none_or(|max| file.size <= max)
        })
        .collect();
    matched.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
