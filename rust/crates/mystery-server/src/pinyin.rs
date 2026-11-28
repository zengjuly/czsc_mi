//! 拼音首字母检索（W104 迁移，P0-1）。
//! 映射表由 pypinyin 0.55 对全市场 5589 只股票名称的 1426 个汉字预生成，
//! include_str! 编译进二进制，运行时零依赖、零 IO。
//! 语义对齐 Python mystery/core/pinyin.py::initials/matches：
//!   - 中文取首字母；非中文（字母/数字）保留；其余符号剔除；统一大写。
//!   - 未在表中的汉字忽略（不伪造），与 pypinyin 缺失降级一致。

use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE_TSV: &str = include_str!("pinyin_table.tsv");

fn table() -> &'static HashMap<char, char> {
    static T: OnceLock<HashMap<char, char>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::with_capacity(1500);
        for line in TABLE_TSV.lines() {
            let mut it = line.split('\t');
            if let (Some(ch), Some(v)) = (it.next(), it.next()) {
                let mut vc = v.chars();
                if let (Some(c), Some(chc)) = (ch.chars().next(), vc.next()) {
                    if vc.next().is_none() { // 单字母
                        m.insert(c, chc);
                    }
                }
            }
        }
        m
    })
}

/// 文本 → 拼音首字母大写串。中文查表，ASCII 字母数字保留，符号剔除。
/// 例：贵州茅台→GZMT，ST荃银→STQY，沪深300→HS300。
pub fn initials(text: &str) -> String {
    let t = table();
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else if let Some(v) = t.get(&ch) {
            out.push(*v);
        }
        // 其它字符（空格/括号/符号/未收录汉字）忽略
    }
    out
}

/// 关键字是否命中名称本身或首字母（均大小写不敏感），对齐 Python matches()。
pub fn matches(name: &str, keyword: &str) -> bool {
    let kw = keyword.trim().to_ascii_uppercase();
    if kw.is_empty() { return false; }
    if name.to_ascii_uppercase().contains(&kw) { return true; }
    let py = initials(name);
    !py.is_empty() && py.contains(&kw)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initials_basic() {
        assert_eq!(initials("贵州茅台"), "GZMT");
        assert_eq!(initials("ST荃银"), "STQY");
        assert_eq!(initials("沪深300"), "HS300");
        assert_eq!(initials("半导体"), "BDT");
    }
    #[test]
    fn matches_basic() {
        assert!(matches("贵州茅台", "gzmt"));
        assert!(matches("贵州茅台", "GZ"));
        assert!(matches("贵州茅台", "茅台"));
        assert!(matches("半导体", "bd"));
        assert!(matches("TCL科技", "tcl"));
        assert!(!matches("贵州茅台", "xyz"));
    }
}
