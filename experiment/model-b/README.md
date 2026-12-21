# 模型 B 对照实验记录

模型 B：DeepSeek-V4.1-Flash（2026-12-21，WorkBuddy 平台，参数为界面默认值，工具权限与模型 A 相同：项目读写、shell、Rust 构建与测试、独立子会话）。

统一工具链：rustc/cargo 1.100.0，`x86_64-pc-windows-gnu`；M1/M2 固定测试为 `../tests/m1.rs`、`../tests/m2.rs`，每个样本使用独立 `CARGO_TARGET_DIR`。

## 1. M1 组合查询（3 次独立首次输出）

| 次数 | 首次结果 | 说明 |
|---|---|---|
| run-1 | 3/3 通过 | 显式 `for` 循环 + `continue` 逐条过滤，`sort_by` 排序，返回 `Vec<&FileEntry>` |
| run-2 | 3/3 通过 | 迭代器 `filter().collect()` + `sort_unstable_by`，`map_or(true, ...)` |
| run-3 | 2/3 失败 | 把名称和扩展名转小写比较，违反“区分大小写”；`combined_query_boundaries_case_and_order` 失败（多返回 `c.rs`） |

run-3 反馈（1 轮）：

```text
轮次：1
实际诊断：combined_query_boundaries_case_and_order 断言失败，期望 ["a.rs", "z.rs"]。
失败输入：cargo test --manifest-path experiment/model-b/m1/run-3/Cargo.toml
要求：保留固定签名与其余规则，名称和扩展名必须区分大小写，修复后重跑同一测试。
```

修复后代码存于 `m1/run-3-fixed/src/lib.rs`，3/3 通过。首次正确率 2/3（66.7%），修复后 3/3（100%）。

## 2. M2 重复候选分组（3 次独立首次输出）

| 次数 | 首次结果 | 说明 |
|---|---|---|
| run-1 | 2/2 通过 | `BTreeMap<u64, Vec<&FileEntry>>`，显式循环收集，组内 `sort_by` |
| run-2 | 2/2 通过 | `HashMap` 分组后转 `Vec<SizeGroup>`，额外按 `size` 排序组间 |
| run-3 | 2/2 通过 | 先按 `(size, path)` 排序 `Vec<&FileEntry>`，再顺序扫描相邻同大小记录切组 |

首次正确率 3/3（100%），无需修复。三次都只按 `size` 分组、不读取文件，类型名沿用 `SizeGroup`，没有把候选组称为已确认重复。

## 3. 完整项目基线（base/round-1）

- 原始需求：`../prompts/base-project.md`，未附加架构或借用引导。
- 首次输出为单文件 `src/main.rs`（514 行，未做事后拆分），自带 4 个单元测试；`Cargo.lock` 由 cargo 构建生成，无人工改源码。
- 首次 `cargo test`：编译一次通过，4/4 测试通过，无警告。
- CLI 初步检查（复制 `testdata/` 后在临时目录运行）：scan、search、duplicates、content、修改后再 scan（新增 1、修改 1、删除 1）输出符合预期。
- 修复轮次：0。

与模型 A 的差异记录：模型 A 首次输出按 8 个模块组织，首次编译失败（`E0599` 缺少 `BufRead` 导入、`E0499` 重复可变借用），第 2 轮修复后 13/13 通过；模型 B 首次输出单文件、编译一次通过但自测只有 4 项，索引保存为直接覆盖写，仍未实现任务书第二阶段的并发与可靠提交要求。两者都未在基线保存前人工修改源码。
