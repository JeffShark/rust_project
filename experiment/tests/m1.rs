use experiment_m1::{FileEntry, Query, search};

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
fn combined_query_boundaries_case_and_order() {
    let files = vec![
        entry("z.rs", "main.rs", Some("rs"), 10),
        entry("a.rs", "main.rs", Some("rs"), 10),
        entry("b.txt", "main.txt", Some("txt"), 10),
        entry("c.rs", "Main.rs", Some("rs"), 10),
        entry("d.rs", "main.rs", Some("RS"), 10),
        entry("e.rs", "main.rs", Some("rs"), 9),
        entry("f.rs", "main.rs", Some("rs"), 11),
        entry("g.rs", "other.rs", Some("rs"), 10),
    ];
    let original = files.clone();
    let query = Query {
        name: Some("main".into()),
        extension: Some("rs".into()),
        min_size: Some(10),
        max_size: Some(10),
    };
    let paths: Vec<_> = search(&files, &query)
        .iter()
        .map(|file| file.relative_path.as_str())
        .collect();
    assert_eq!(paths, ["a.rs", "z.rs"]);
    assert_eq!(files, original);
}

#[test]
fn absent_conditions_match_all_and_sort() {
    let files = vec![entry("z", "z", None, 0), entry("a", "a", None, 0)];
    let original = files.clone();
    let paths: Vec<_> = search(&files, &Query::default())
        .iter()
        .map(|file| file.relative_path.as_str())
        .collect();
    assert_eq!(paths, ["a", "z"]);
    assert_eq!(files, original);
}

#[test]
fn extension_must_match_exactly() {
    let files = vec![entry("a", "a", None, 3), entry("b.rs", "b.rs", Some("rs"), 3)];
    let query = Query { extension: Some("rs".into()), ..Query::default() };
    let result = search(&files, &query);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].relative_path, "b.rs");
}
