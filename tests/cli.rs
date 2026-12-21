use file_tool::index::Index;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run(arguments: &[&str], current_dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_file-tool"))
        .args(arguments)
        .current_dir(current_dir)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn complete_cli_workflow_and_index_update() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"same\nneedle a\n").unwrap();
    fs::write(root.join("b.txt"), b"same\nneedle a\n").unwrap();
    fs::write(root.join("c.txt"), b"diff\nneedle c\n").unwrap();
    fs::write(root.join(".hidden"), b"hidden").unwrap();
    fs::write(root.join("binary.dat"), b"needle\0").unwrap();

    // 不传 --index，验证默认路径；索引位于扫描根目录之外。
    let output = run(&["scan", root.to_str().unwrap()], temp.path());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout(&output).contains("成功 5，跳过 0，失败 0"));

    let output = run(
        &[
            "search",
            "--name",
            "a.",
            "--extension",
            "txt",
            "--min-size",
            "14",
            "--max-size",
            "14",
        ],
        temp.path(),
    );
    assert!(output.status.success());
    assert!(stdout(&output).contains("a.txt"));
    assert!(stdout(&output).contains("共匹配 1 个文件"));

    let output = run(&["duplicates"], temp.path());
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("重复组 1"));
    assert!(text.contains("a.txt"));
    assert!(text.contains("b.txt"));
    assert!(!text.contains("  c.txt\n"));
    assert!(text.contains("理论可节省 14 字节"));

    let output = run(&["content", "needle"], temp.path());
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("a.txt:2:needle a"));
    assert!(text.contains("c.txt:2:needle c"));
    assert!(text.contains("跳过（二进制文件）: binary.dat"));

    // 用大小变化表示修改，避免依赖不同文件系统的修改时间精度。
    fs::write(root.join("a.txt"), b"changed and longer\n").unwrap();
    fs::write(root.join("new.rs"), b"fn main() {}\n").unwrap();
    fs::remove_file(root.join("b.txt")).unwrap();
    let output = run(&["scan", root.to_str().unwrap()], temp.path());
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("新增 1，修改 1，删除 1"));
    assert!(text.contains("新增: new.rs"));
    assert!(text.contains("修改: a.txt"));
    assert!(text.contains("删除: b.txt"));

    let index = Index::load(&temp.path().join("file-index.json")).unwrap();
    assert!(!index.files.iter().any(|file| file.relative_path == "b.txt"));
    assert!(
        index
            .files
            .iter()
            .any(|file| file.relative_path == "new.rs")
    );
}

#[test]
fn duplicate_read_failure_does_not_stop_other_groups() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"aaaa").unwrap();
    fs::write(root.join("b.txt"), b"aaaa").unwrap();
    fs::write(root.join("c.txt"), b"cccc").unwrap();
    fs::write(root.join("d.txt"), b"cccc").unwrap();
    assert!(
        run(&["scan", root.to_str().unwrap()], temp.path())
            .status
            .success()
    );

    // b 已在索引中，但分析前被移走；c/d 仍须完成分析。
    fs::remove_file(root.join("b.txt")).unwrap();
    let output = run(&["duplicates"], temp.path());
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("b.txt"));
    let text = stdout(&output);
    assert!(text.contains("c.txt"));
    assert!(text.contains("d.txt"));
    assert!(text.contains("共 1 个重复组"));
}
