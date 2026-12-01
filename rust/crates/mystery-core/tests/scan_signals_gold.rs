//! scan_signals 扫描信号分类金标对拍（W255 / scan_market 阶段4第2批）。
//! 逐字段对齐 Python classify / filter_by_signal / _three_resonance_of：
//! 15 真实+合成用例 + 9 信号过滤 + 三级共振只读。
use mystery_core::scan_signals as ss;
use serde_json::Value;

const GOLD: &str = include_str!("fixtures/scan_signals_gold.json");

/// 递归比较，浮点用 1e-9 容差，其余严格（含键集合一致）。
fn assert_json_eq(got: &Value, exp: &Value, path: &str) {
    match (got, exp) {
        (Value::Number(a), Value::Number(b)) => {
            let (x, y) = (a.as_f64().unwrap_or(f64::NAN), b.as_f64().unwrap_or(f64::NAN));
            assert!((x - y).abs() <= 1e-9, "{}: number got {} != exp {}", path, x, y);
        }
        (Value::String(a), Value::String(b)) => assert_eq!(a, b, "{}: string mismatch", path),
        (Value::Bool(a), Value::Bool(b)) => assert_eq!(a, b, "{}: bool mismatch", path),
        (Value::Null, Value::Null) => {}
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{}: array len {} != {}", path, a.len(), b.len());
            for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
                assert_json_eq(x, y, &format!("{}[{}]", path, i));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(a.len(), b.len(), "{}: object keys {:?} vs {:?}",
                       path, a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
            for (k, v) in a {
                let ev = b.get(k).unwrap_or_else(|| panic!("{}: missing key {}", path, k));
                assert_json_eq(v, ev, &format!("{}.{}", path, k));
            }
        }
        _ => panic!("{}: type mismatch got {:?} exp {:?}", path, got, exp),
    }
}

#[test]
fn classify_matches_python_gold() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    for (name, c) in gold["cases"].as_object().unwrap() {
        let got = ss::classify(&c["input"]);
        assert_json_eq(&got, &c["expect_classify"], &format!("{}", name));
    }
}

#[test]
fn filter_matches_python_gold() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    // 每条输入先 Rust classify 打平（模拟真实扫描 d.update(classify(d))）
    let mut named: Vec<(String, Value)> = Vec::new();
    for r in gold["filter_results"].as_array().unwrap() {
        let name = r["name"].as_str().unwrap().to_string();
        let mut flat = r["input"].clone();
        let cls = ss::classify(&flat);
        if let (Some(obj), Some(co)) = (flat.as_object_mut(), cls.as_object()) {
            for (k, v) in co { obj.insert(k.clone(), v.clone()); }
        }
        named.push((name, flat));
    }
    let results: Vec<Value> = named.iter().map(|(_, v)| v.clone()).collect();

    // 过滤对拍：期望是名字列表
    for (sig, expect_names) in gold["filter"].as_object().unwrap() {
        let got = ss::filter_by_signal(&results, sig);
        // filter_by_signal 保序返回克隆，按值匹配回 named 中的 name
        let got_names: Vec<String> = got.iter().map(|g| {
            named.iter().find(|(_, v)| v == g).map(|(n, _)| n.clone())
                .unwrap_or_else(|| "?".into())
        }).collect();
        let exp_names: Vec<String> = expect_names.as_array().unwrap()
            .iter().map(|x| x.as_str().unwrap().to_string()).collect();
        assert_eq!(got_names, exp_names, "filter[{}] mismatch", sig);
    }

    // 三级共振只对 r0..r4 逐条比对
    for (name, expect) in gold["resonance"].as_object().unwrap() {
        let inp = gold["filter_results"].as_array().unwrap().iter()
            .find(|r| r["name"].as_str() == Some(name.as_str()))
            .map(|r| r["input"].clone()).unwrap();
        assert_eq!(ss::three_resonance_of(&inp), expect.as_bool().unwrap(),
                   "three_resonance[{}] mismatch", name);
    }
}
