//! mystery-server::tdx_industries —— 通达信经典二级行业 56 个权威清单（W535）。
//!
//! 清单来自用户提供的经典体系（一级归口 T01~T13，二级 8803xx~8804xx），
//! 剔除无行情的铁路 880457 后正好 56 个。用 include_str! 编译进二进制，
//! 运行时零 IO、零外部依赖，供日报「行业板块」sheet 与板块强度表统一口径。
//!
//! 索引代码与同花顺 ths_881/884 严格隔离（同为 881xxx 含义不同），
//! 前缀统一 tdx_880xxx，行情源 tdx-api /api/index（外部服务保持 Python）。

use serde_json::Value;

const MANIFEST_JSON: &str = include_str!("tdx_classic_56.json");

/// 单个通达信经典行业：(展示名, 指数代码 6 位, 一级归口)。
pub type Industry = (&'static str, &'static str, &'static str);

static INDUSTRIES: std::sync::OnceLock<Vec<Industry>> = std::sync::OnceLock::new();

fn industries() -> &'static Vec<Industry> {
    INDUSTRIES.get_or_init(|| {
        let v: Value = serde_json::from_str(MANIFEST_JSON).unwrap_or(Value::Null);
        let mut out: Vec<Industry> = Vec::new();
        if let Some(arr) = v.get("industries").and_then(|x| x.as_array()) {
            for it in arr {
                let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
                let code = it.get("code").and_then(|x| x.as_str()).unwrap_or("");
                let l1 = it.get("level1").and_then(|x| x.as_str()).unwrap_or("");
                if name.is_empty() || code.is_empty() { continue; }
                out.push((
                    Box::leak(name.to_string().into_boxed_str()),
                    Box::leak(code.to_string().into_boxed_str()),
                    Box::leak(l1.to_string().into_boxed_str()),
                ));
            }
        }
        out
    })
}

/// 全部 56 个通达信经典行业（顺序与清单文件一致）。
pub fn list() -> &'static Vec<Industry> {
    industries()
}

/// sector_kline 存储格式：tdx_880xxx。
pub fn kline_code(code6: &str) -> String {
    format!("tdx_{}", code6)
}

/// 清单数量（自检用，应为 56）。
pub fn count() -> usize {
    industries().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_has_56_industries() {
        assert_eq!(count(), 56, "通达信经典行业清单应为 56 个");
    }

    #[test]
    fn agriculture_present_with_correct_code() {
        let found = list().iter().find(|(n, _, _)| *n == "农林牧渔");
        assert!(found.is_some(), "缺少农林牧渔");
        let (_, code, l1) = found.unwrap();
        assert_eq!(*code, "880360");
        assert_eq!(*l1, "日常消费");
    }

    #[test]
    fn codes_are_unique_and_classic_range() {
        let mut seen = std::collections::HashSet::new();
        for (_, code, _) in list() {
            assert!(seen.insert(*code), "重复代码 {}", code);
            assert!(code.starts_with("880"), "非经典二级行业代码 {}", code);
            assert_eq!(code.len(), 6);
        }
    }

    #[test]
    fn kline_code_prefix() {
        assert_eq!(kline_code("880360"), "tdx_880360");
    }

    #[test]
    fn wenfang_xiuxian_uses_authoritative_code() {
        // W-20261212：通达信主站 tdzs 权威映射 文教休闲=880422（旧清单误写 880423=酒店餐饮）。
        // 板块强度表/日报/钻取三处统一口径，防止代码与名称错位。
        let found = list().iter().find(|(n, _, _)| *n == "文教休闲");
        assert!(found.is_some(), "缺少文教休闲");
        assert_eq!(found.unwrap().1, "880422");
        // 酒店餐饮才是 880423，不得与文教休闲互换。
        let hotel = list().iter().find(|(n, _, _)| *n == "酒店餐饮").unwrap();
        assert_eq!(hotel.1, "880423");
    }

    #[test]
    fn all_codes_match_authoritative_tdx_names() {
        // 关键易错组：W262 遗留的整体错位区间，逐一锁定权威代码。
        let expect = [
            ("家居用品", "880399"), ("医药", "880400"), ("商业连锁", "880406"),
            ("商贸代理", "880414"), ("传媒娱乐", "880418"), ("广告包装", "880421"),
            ("文教休闲", "880422"), ("酒店餐饮", "880423"), ("旅游", "880424"),
            ("水运", "880461"), ("空运", "880462"), ("公路", "880463"),
            ("仓储物流", "880464"), ("供气供热", "880455"), ("环境保护", "880456"),
            ("IT设备", "880489"),
        ];
        for (name, code) in expect {
            let got = list().iter().find(|(n, _, _)| *n == name);
            assert!(got.is_some(), "缺少 {}", name);
            assert_eq!(got.unwrap().1, code, "{} 代码错误", name);
        }
    }
}
