//! `contracts/wmh-io/wmh.schema.json` との照らし合わせ。そこで使っている書き方だけに対応し、
//! 知らない書き方があれば止まる。

use regex::Regex;
use serde_json::Value;

use super::contract;

/// 注記だけの書き方
const NOTES: [&str; 1] = ["description"];

/// 約束の形にないが、足している、`detail` の項目
const ADDED: [&str; 1] = ["group_title"];

/// 返事の全体が、`op` の形と、終了コードの表に合うか
pub fn check(op: &str, reply: &Value, exit: i32) {
    // 戻す操作を試したときの位置は、まだ決まらないので `null`。約束の形は、文字だけを認める
    let mut tried = reply.clone();
    if op == "backup restore" && tried["data"]["resync"] == true {
        assert_eq!(tried["data"]["position"].take(), Value::Null);
        tried["data"]["position"] = "まだ決まらない".into();
    }
    let reply = &tried;
    let (schema, ops) = (
        contract("wmh-io/wmh.schema.json"),
        contract("wmh-io/ops.json"),
    );
    let defs = &schema["$defs"];
    let ok = reply["ok"] == true;
    let mut found = Vec::new();
    compare(
        reply,
        &defs[if ok { "ok" } else { "error" }],
        defs,
        "$",
        &mut found,
    );
    let code = if ok {
        "ok"
    } else {
        reply["error"]["code"].as_str().unwrap()
    };
    let listed = ops["exit_codes"][exit.to_string()].as_array();
    if !listed.is_some_and(|all| all.iter().any(|own| own == code)) {
        found.push(format!("終了コード {exit} が、{code} に合わない"));
    }
    let known = ops["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|own| own["op"] == op);
    if let (true, Some(known)) = (ok, known) {
        let data = &defs[known["data"].as_str().unwrap()];
        compare(&reply["data"], data, defs, "$.data", &mut found);
        for item in reply["data"]["items"].as_array().into_iter().flatten() {
            if !item["detail"].is_null() {
                let kind = item["ref"].as_str().unwrap()[4..]
                    .split('/')
                    .next()
                    .unwrap();
                let shape = &defs[format!("detail_{kind}")];
                compare(&item["detail"], shape, defs, "$.detail", &mut found);
                // 書き漏れと、約束にない項目を見つける
                let known = shape["properties"].as_object().unwrap();
                let extra = item["detail"].as_object().unwrap().keys();
                let extra =
                    extra.filter(|key| !known.contains_key(*key) && !ADDED.contains(&key.as_str()));
                found.extend(extra.map(|key| format!("約束にない項目: {key}")));
            }
        }
    }
    assert!(found.is_empty(), "{op}: {found:#?}\n{reply}");
}

/// `shape` に合わない所
pub fn differences(value: &Value, shape: &Value, defs: &Value) -> Vec<String> {
    let mut found = Vec::new();
    compare(value, shape, defs, "$", &mut found);
    found
}

fn compare(value: &Value, shape: &Value, defs: &Value, at: &str, found: &mut Vec<String>) {
    let empty = Vec::new();
    for (rule, own) in shape.as_object().expect("形の定義がない") {
        match rule.as_str() {
            "$ref" => {
                let name = own.as_str().unwrap().rsplit('/').next().unwrap();
                return compare(value, &defs[name], defs, at, found);
            }
            "anyOf" => {
                let fits = own.as_array().unwrap().iter().any(|shape| {
                    let mut inner = Vec::new();
                    compare(value, shape, defs, at, &mut inner);
                    inner.is_empty()
                });
                if !fits {
                    wrong(found, at, &format!("どの形にも合わない: {value}"));
                }
            }
            "const" if value != own => wrong(found, at, "決まった値ではない"),
            "enum" if !own.as_array().unwrap().contains(value) => wrong(found, at, "選べない値"),
            "type" => {
                let fits = match own.as_str().unwrap() {
                    "object" => value.is_object(),
                    "array" => value.is_array(),
                    "string" => value.is_string(),
                    "boolean" => value.is_boolean(),
                    "null" => value.is_null(),
                    "integer" => value.is_i64() || value.is_u64(),
                    other => panic!("知らない型: {other}"),
                };
                if !fits {
                    return wrong(found, at, &format!("型が違う（{own}）: {value}"));
                }
            }
            "minimum" if value.as_i64() < own.as_i64() => wrong(found, at, "小さすぎる"),
            "minLength" | "maxLength" => {
                let size = value.as_str().unwrap_or_default().chars().count() as u64;
                let limit = own.as_u64().unwrap();
                if (rule == "minLength" && size < limit) || (rule == "maxLength" && size > limit) {
                    wrong(found, at, "長さが合わない");
                }
            }
            "pattern" => {
                let pattern = Regex::new(own.as_str().unwrap()).unwrap();
                if !value.as_str().is_some_and(|text| pattern.is_match(text)) {
                    wrong(found, at, &format!("書き方が合わない: {value}"));
                }
            }
            "minItems"
                if (value.as_array().unwrap_or(&empty).len() as u64) < own.as_u64().unwrap() =>
            {
                wrong(found, at, "少なすぎる");
            }
            "items" => {
                for (no, item) in value.as_array().unwrap_or(&empty).iter().enumerate() {
                    compare(item, own, defs, &format!("{at}[{no}]"), found);
                }
                continue;
            }
            "required" => {
                for name in own.as_array().unwrap() {
                    if value.get(name.as_str().unwrap()).is_none() {
                        wrong(found, at, &format!("{name} がない"));
                    }
                }
            }
            "properties" => {
                for (name, shape) in own.as_object().unwrap() {
                    if let Some(value) = value.get(name) {
                        compare(value, shape, defs, &format!("{at}.{name}"), found);
                    }
                }
                continue;
            }
            "additionalProperties" => {
                let known = shape["properties"].as_object();
                for (name, value) in value.as_object().into_iter().flatten() {
                    if known.is_some_and(|known| known.contains_key(name)) {
                        continue;
                    }
                    match own {
                        Value::Bool(true) => {}
                        Value::Bool(false) => found.push(format!("{at}: 知らない項目 {name}")),
                        shape => compare(value, shape, defs, &format!("{at}.{name}"), found),
                    }
                }
                continue;
            }
            "minProperties"
                if (value.as_object().map_or(0, serde_json::Map::len) as u64)
                    < own.as_u64().unwrap() =>
            {
                wrong(found, at, "項目が少なすぎる");
            }
            "const" | "enum" | "minimum" | "minItems" | "minProperties" => {}
            other if NOTES.contains(&other) => {}
            other => panic!("知らない書き方: {other}"),
        }
    }
}

fn wrong(found: &mut Vec<String>, at: &str, why: &str) {
    found.push(format!("{at}: {why}"));
}
