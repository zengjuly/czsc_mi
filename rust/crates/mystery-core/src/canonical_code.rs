//! mystery-core::canonical_code — 归一化证券编码（唯一真相源，纯函数）。
//!
//! 与 Python `mystery/adapters/canonical.py` 逐条对齐，行为等价。
//!
//! 历史上每个行情源/存储层各用一套编码格式，同一标的不同写法反复引发
//! "错码/空名/查不到" bug。本模块定义归一编码 `CanonicalCode`：
//!
//! - kind：Stock / Index / Sector / Etf（Etf 按 Stock 处理）
//! - exchange：SH / SZ / BJ（板块固定 SH）
//! - digits：6 位纯数字
//! - source：板块体系 Tdx / Ths；股票/指数为空
//!
//! 归一键（TDX 风格，显式带类别，消除 000001.SH 指数 vs 000001.SZ 股票歧义）:
//! ```text
//! STOCK.SH.600519 / INDEX.SH.000001 / SECTOR.TDX.880360
//! ```
//! 各 adapter 只在边界做 归一 <->  adapter 编码转换：
//! `to_db` (sh.600519) / `to_macd` (600519.SH) / `to_tdx_api` (SH600519) /
//! `to_tdx_local` (sh600519) / `to_ths` (600519.SH / 886015.TI) /
//! `to_frontend` (sh.000001 / 513130 / tdx_880360)。

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodeKind {
    Stock,
    Index,
    Sector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodeSource {
    Tdx,
    Ths,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CanonicalCode {
    pub kind: CodeKind,
    pub exchange: String,
    pub digits: String,
    pub source: CodeSource,
}

impl fmt::Display for CanonicalCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.key())
    }
}

impl CanonicalCode {
    /// 归一键（TDX 风格）。板块带体系段。
    pub fn key(&self) -> String {
        match self.kind {
            CodeKind::Sector => {
                let src = match self.source {
                    CodeSource::Ths => "THS",
                    _ => "TDX",
                };
                format!("SECTOR.{}.{}.{}", self.exchange, src, self.digits)
            }
            CodeKind::Index => format!("INDEX.{}.{}", self.exchange, self.digits),
            CodeKind::Stock => format!("STOCK.{}.{}", self.exchange, self.digits),
        }
    }

    fn src_lower(&self) -> &'static str {
        match self.source {
            CodeSource::Ths => "ths",
            _ => "tdx",
        }
    }

    /// 内部展示：股票/指数/ETF -> 600519.SH；板块 -> tdx_880360。
    pub fn to_internal(&self) -> String {
        if self.kind == CodeKind::Sector {
            format!("{}_{}", self.src_lower(), self.digits)
        } else {
            format!("{}.{}", self.digits, self.exchange)
        }
    }

    /// mystery_cache.db：股票/指数 sh.600519；板块 tdx_880360 / ths_886015。
    pub fn to_db(&self) -> String {
        if self.kind == CodeKind::Sector {
            format!("{}_{}", self.src_lower(), self.digits)
        } else {
            format!("{}.{}", self.exchange.to_ascii_lowercase(), self.digits)
        }
    }

    /// macd_state：600519.SH（指数/ETF 同）。
    pub fn to_macd(&self) -> String {
        format!("{}.{}", self.digits, self.exchange)
    }

    /// tdx-api：SH600519。
    pub fn to_tdx_api(&self) -> String {
        format!("{}{}", self.exchange, self.digits)
    }

    /// tdx 本地 .day：sh600519。
    pub fn to_tdx_local(&self) -> String {
        format!("{}{}", self.exchange.to_ascii_lowercase(), self.digits)
    }

    /// 同花顺扶摇：股票 600519.SH；板块指数 886015.TI。
    pub fn to_ths(&self) -> String {
        if self.kind == CodeKind::Sector {
            format!("{}.TI", self.digits)
        } else {
            format!("{}.{}", self.digits, self.exchange)
        }
    }

    /// 前端：指数 sh.000001；股票/ETF 600519.SH；板块 tdx_880360。
    pub fn to_frontend(&self) -> String {
        match self.kind {
            CodeKind::Sector => format!("{}_{}", self.src_lower(), self.digits),
            CodeKind::Index => format!("{}.{}", self.exchange.to_ascii_lowercase(), self.digits),
            CodeKind::Stock => format!("{}.{}", self.digits, self.exchange),
        }
    }

    pub fn is_bj(&self) -> bool {
        self.exchange == "BJ"
    }

    /// 从任意已知格式解析；kind_hint 可消歧 stock/index/sector。
    pub fn parse(code: &str, kind_hint: Option<CodeKind>) -> Result<Self, String> {
        let s = code.trim();
        if s.is_empty() {
            return Err("空编码".into());
        }
        let up = s.to_ascii_uppercase();

        // 1) 板块归一键：SECTOR.SH.TDX.880360 / SECTOR.TDX.880360
        if up.starts_with("SECTOR.") {
            let parts: Vec<&str> = up.split('.').collect();
            let (src, digits) = if parts.len() == 4 {
                (parts[2], parts[3])
            } else if parts.len() == 3 {
                (parts[1], parts[2])
            } else {
                return Err(format!("无法识别的板块归一键: {}", code));
            };
            let source = match src {
                "THS" => CodeSource::Ths,
                _ => CodeSource::Tdx,
            };
            return Ok(CanonicalCode {
                kind: CodeKind::Sector,
                exchange: "SH".into(),
                digits: digits.into(),
                source,
            });
        }

        // 2) 股票/指数归一键：STOCK.SH.600519 / INDEX.SH.000001
        if up.starts_with("STOCK.") || up.starts_with("INDEX.") {
            let parts: Vec<&str> = up.split('.').collect();
            if parts.len() != 3 {
                return Err(format!("无法识别的归一键: {}", code));
            }
            let kind = if parts[0] == "INDEX" { CodeKind::Index } else { CodeKind::Stock };
            return Ok(CanonicalCode {
                kind,
                exchange: parts[1].into(),
                digits: parts[2].into(),
                source: CodeSource::None,
            });
        }

        // 3) 板块体系前缀 tdx_880360 / ths_886015
        let lower = s.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("tdx_") {
            if rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_digit()) {
                return Ok(Self::sector(rest, CodeSource::Tdx));
            }
        }
        if let Some(rest) = lower.strip_prefix("ths_") {
            if rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_digit()) {
                return Ok(Self::sector(rest, CodeSource::Ths));
            }
        }

        // 4) 板块 .TI 后缀 886015.TI
        if let Some((left, right)) = s.split_once('.') {
            if right.eq_ignore_ascii_case("TI") && left.len() == 6 && left.bytes().all(|b| b.is_ascii_digit()) {
                return Ok(Self::sector(left, infer_sector_source(left)));
            }
        }

        // 5) 显式板块的裸代码
        if kind_hint == Some(CodeKind::Sector) {
            let digits = extract_digits(s)?;
            return Ok(Self::sector(&digits, infer_sector_source(&digits)));
        }

        // 6) 内部/展示 600519.SH
        if let Some((left, right)) = s.split_once('.') {
            let ru = right.to_ascii_uppercase();
            if is_exchange(&ru) && left.len() == 6 && left.bytes().all(|b| b.is_ascii_digit()) {
                let kind = kind_hint.unwrap_or_else(|| infer_kind(left, &ru));
                let source = if kind == CodeKind::Sector { infer_sector_source(left) } else { CodeSource::None };
                return Ok(CanonicalCode { kind, exchange: ru, digits: left.into(), source });
            }
            // 库内 sh.600519
            let lu = left.to_ascii_lowercase();
            if is_exchange(&lu.to_ascii_uppercase()) && right.len() == 6 && right.bytes().all(|b| b.is_ascii_digit()) {
                let ex = lu.to_ascii_uppercase();
                let kind = kind_hint.unwrap_or_else(|| infer_kind(right, &ex));
                let source = if kind == CodeKind::Sector { infer_sector_source(right) } else { CodeSource::None };
                return Ok(CanonicalCode { kind, exchange: ex, digits: right.into(), source });
            }
        }

        // 7) 前缀6位 sh600519 / SH600519（2 字母交易所 + 6 位数字 = 8 字符）
        if s.len() == 8 {
            let ex = &s[..2];
            if is_exchange(&ex.to_ascii_uppercase()) {
                let digits = &s[2..];
                if digits.bytes().all(|b| b.is_ascii_digit()) {
                    let exu = ex.to_ascii_uppercase();
                    let kind = kind_hint.unwrap_or_else(|| infer_kind(digits, &exu));
                    let source = if kind == CodeKind::Sector { infer_sector_source(digits) } else { CodeSource::None };
                    return Ok(CanonicalCode { kind, exchange: exu, digits: digits.into(), source });
                }
            }
        }

        // 8) 纯 6 位
        if s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()) {
            if kind_hint == Some(CodeKind::Sector) || is_sector_digits(s) {
                return Ok(Self::sector(s, infer_sector_source(s)));
            }
            let ex = infer_exchange(s)?;
            let kind = kind_hint.unwrap_or_else(|| infer_kind(s, &ex));
            return Ok(CanonicalCode { kind, exchange: ex, digits: s.into(), source: CodeSource::None });
        }

        Err(format!("无法识别的编码: {}", code))
    }

    fn sector(digits: &str, source: CodeSource) -> Self {
        CanonicalCode {
            kind: CodeKind::Sector,
            exchange: "SH".into(),
            digits: digits.into(),
            source,
        }
    }
}

fn is_exchange(s: &str) -> bool {
    matches!(s, "SH" | "SZ" | "BJ")
}

fn extract_digits(s: &str) -> Result<String, String> {
    let d: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() == 6 { Ok(d) } else { Err(format!("编码中找不到6位数字: {}", s)) }
}

fn infer_exchange(digits: &str) -> Result<String, String> {
    if digits.starts_with("400") || digits.starts_with("410") || digits.starts_with("420") {
        return Err(format!("老三板代码 {} 需带交易所前缀", digits));
    }
    if digits.starts_with("43") || digits.starts_with("83") || digits.starts_with("87") || digits.starts_with("92") {
        return Ok("BJ".into());
    }
    if digits.starts_with('5') || digits.starts_with('6') || digits.starts_with('9') {
        return Ok("SH".into());
    }
    Ok("SZ".into())
}

fn infer_kind(digits: &str, exchange: &str) -> CodeKind {
    if exchange == "SH" && digits.starts_with("000") {
        return CodeKind::Index;
    }
    if exchange == "SZ" && digits.starts_with("399") {
        return CodeKind::Index;
    }
    CodeKind::Stock
}

fn is_sector_digits(digits: &str) -> bool {
    // 880=通达信；881/884/885/886/887=同花顺行业/概念（对齐 native_sector.rs）
    digits.starts_with("880") || digits.starts_with("881") || digits.starts_with("884")
        || digits.starts_with("885") || digits.starts_with("886") || digits.starts_with("887")
}

fn infer_sector_source(digits: &str) -> CodeSource {
    if digits.starts_with("881") || digits.starts_with("884") || digits.starts_with("885")
        || digits.starts_with("886") || digits.starts_with("887")
    {
        CodeSource::Ths
    } else {
        CodeSource::Tdx
    }
}

/// 便捷函数：任意编码 -> 归一键。
pub fn canonical_key(code: &str, kind_hint: Option<CodeKind>) -> Result<String, String> {
    Ok(CanonicalCode::parse(code, kind_hint)?.key())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_inputs_same_key() {
        for raw in ["600519.SH", "sh.600519", "sh600519", "SH600519", "600519", "STOCK.SH.600519"] {
            let c = CanonicalCode::parse(raw, None).unwrap();
            assert_eq!(c.kind, CodeKind::Stock);
            assert_eq!(c.key(), "STOCK.SH.600519", "raw={}", raw);
        }
    }

    #[test]
    fn stock_all_adapter_formats() {
        let c = CanonicalCode::parse("600519.SH", None).unwrap();
        assert_eq!(c.to_internal(), "600519.SH");
        assert_eq!(c.to_db(), "sh.600519");
        assert_eq!(c.to_macd(), "600519.SH");
        assert_eq!(c.to_tdx_api(), "SH600519");
        assert_eq!(c.to_tdx_local(), "sh600519");
        assert_eq!(c.to_ths(), "600519.SH");
        assert_eq!(c.to_frontend(), "600519.SH");
    }

    #[test]
    fn disambiguation_000001() {
        let idx = CanonicalCode::parse("000001.SH", None).unwrap();
        let stk = CanonicalCode::parse("000001.SZ", None).unwrap();
        assert_eq!(idx.kind, CodeKind::Index);
        assert_eq!(idx.key(), "INDEX.SH.000001");
        assert_eq!(stk.kind, CodeKind::Stock);
        assert_eq!(stk.key(), "STOCK.SZ.000001");
        assert_eq!(idx.to_frontend(), "sh.000001");
        assert_eq!(stk.to_frontend(), "000001.SZ");
        assert_eq!(CanonicalCode::parse(&idx.key(), None).unwrap().key(), idx.key());
        assert_eq!(CanonicalCode::parse(&stk.key(), None).unwrap().key(), stk.key());
    }

    #[test]
    fn index_and_etf() {
        assert_eq!(CanonicalCode::parse("000300.SH", None).unwrap().kind, CodeKind::Index);
        assert_eq!(CanonicalCode::parse("399001.SZ", None).unwrap().kind, CodeKind::Index);
        assert_eq!(CanonicalCode::parse("513130", None).unwrap().to_macd(), "513130.SH");
        assert_eq!(CanonicalCode::parse("159742", None).unwrap().to_macd(), "159742.SZ");
    }

    #[test]
    fn bj_and_old_third_board() {
        let c = CanonicalCode::parse("bj920002", None).unwrap();
        assert_eq!(c.exchange, "BJ");
        assert!(c.is_bj());
        assert_eq!(c.to_db(), "bj.920002");
        assert!(CanonicalCode::parse("400001", None).is_err());
        assert_eq!(CanonicalCode::parse("sh400001", None).unwrap().to_db(), "sh.400001");
    }

    #[test]
    fn sector_tdx_and_ths() {
        for raw in ["tdx_880360", "880360", "880360.TI", "SECTOR.TDX.880360", "SECTOR.SH.TDX.880360"] {
            let hint = if raw == "880360" { Some(CodeKind::Sector) } else { None };
            let c = CanonicalCode::parse(raw, hint).unwrap();
            assert_eq!(c.kind, CodeKind::Sector, "raw={}", raw);
            assert_eq!(c.source, CodeSource::Tdx, "raw={}", raw);
            assert_eq!(c.to_db(), "tdx_880360");
            assert_eq!(c.key(), "SECTOR.SH.TDX.880360");
        }
        let ths = CanonicalCode::parse("ths_886015", None).unwrap();
        assert_eq!(ths.source, CodeSource::Ths);
        assert_eq!(ths.to_db(), "ths_886015");
        assert_eq!(ths.to_ths(), "886015.TI");
        assert_eq!(CanonicalCode::parse("886015.TI", None).unwrap().to_db(), "ths_886015");
    }

    #[test]
    fn roundtrip_all() {
        for raw in ["600519.SH", "000001.SH", "000001.SZ", "513130", "tdx_880360", "ths_886015", "bj920002"] {
            let c = CanonicalCode::parse(raw, None).unwrap();
            let k = c.key();
            assert_eq!(CanonicalCode::parse(&k, None).unwrap().key(), k, "raw={}", raw);
        }
    }
}
