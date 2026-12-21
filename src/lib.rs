//! 文件检索与重复文件分析工具的核心库。
//! 命令行只负责参数和输出，主要规则都放在这里，便于模块化测试。

pub mod analysis;
pub mod content;
pub mod duplicates;
pub mod index;
pub mod model;
pub mod query;
pub mod scanner;
