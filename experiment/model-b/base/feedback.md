# 模型 B 完整项目记录

- 模型：DeepSeek-V4.1-Flash（WorkBuddy 当前可见标识）
- 日期：2026-12-21
- 平台：WorkBuddy
- 可控生成参数：界面未暴露，使用默认值
- 工具权限：项目目录读写、Rust 构建与测试、独立子会话
- 工具链：rustc/cargo 1.100.0，x86_64-pc-windows-gnu
- 文件整理：首次输出即为单个 `src/main.rs`，没有事后拆分或手改源码；`Cargo.lock` 由 cargo 生成

## 第一轮

编译与自测命令：

```bash
CARGO_TARGET_DIR=... cargo test --manifest-path experiment/model-b/base/round-1/Cargo.toml
```

结果：

```text
running 4 tests
test tests::query_combines_conditions_and_sorts ... ok
test tests::query_keeps_input_order ... ok
test tests::duplicate_confirmation_requires_equal_bytes ... ok
test tests::content_search_skips_binary_and_invalid_utf8 ... ok
test result: ok. 4 passed; 0 failed
```

CLI 初步检查（`testdata/` 副本）：

- scan：成功 6，跳过 0，失败 0；新增 6。
- search `--name a --extension txt --min-size 1 --max-size 100`：匹配 `docs/a.txt` 1 个。
- duplicates：1 个重复组（`docs/a.txt`、`docs/b.txt`），理论可节省 27 字节。
- content `needle`：3 行匹配，跳过二进制文件 `binary.dat`。
- 修改 `docs/a.txt`、新增 `new.rs`、删除 `docs/b.txt` 后再次 scan：新增 1，修改 1，删除 1。

结论：首次编译通过，功能检查通过，未使用反馈修复轮次。已知限制与模型 A 基线相同：无 `jobs` 并发、无待核验状态、索引直接覆盖写入，留待人工整合后继续第二阶段开发。
