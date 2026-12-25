//! 書き出し（WMH-41）を、コマンドを起動して確かめる。書き出したファイルは、`docs/export.md` に書いた読み方
//! だけで読む。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use common::world::{World, reference};
use common::{Place, contract};
use rusqlite::Connection;
use serde_json::{Value, json};

const HUMAN: [(&str, &str); 1] = [("WMH_FOR", "human")];

/// 書き出したファイルを、種類ごとに分けたもの
struct Book {
    all: BTreeMap<String, Vec<Value>>,
    texts: BTreeMap<String, String>,
    ops: BTreeMap<String, Value>,
    refs: BTreeMap<String, String>,
}

impl Book {
    fn open(text: &str) -> Self {
        let lines: Vec<Value> = text
            .lines()
            .map(|own| serde_json::from_str(own).unwrap())
            .collect();
        assert_eq!(lines[0]["type"], "export");
        let end = lines.last().unwrap();
        assert_eq!(*end, json!({"type": "end", "lines": lines.len()}));
        let mut all: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for own in lines {
            let kind = own["type"].as_str().unwrap().to_owned();
            all.entry(kind).or_default().push(own);
        }
        let word = |own: &Value| own.as_str().unwrap().to_owned();
        let pairs = |kind: &str, name: &str| {
            let all = all[kind].iter();
            let all = all.map(|own| (word(&own["id"]), word(&own[name])));
            all.collect::<BTreeMap<_, _>>()
        };
        let (texts, refs) = (pairs("text", "text"), pairs("ref", "to"));
        let ops = all["op"].iter();
        let ops = ops.map(|own| (word(&own["op"]), own.clone())).collect();
        Self {
            all,
            texts,
            ops,
            refs,
        }
    }

    fn of(&self, kind: &str) -> &[Value] {
        self.all.get(kind).map_or(&[], Vec::as_slice)
    }

    /// 項目が合う行。`no` の順
    fn find(&self, kind: &str, wanted: &[(&str, &Value)]) -> Vec<&Value> {
        let all = self.of(kind).iter();
        let all = all.filter(|own| wanted.iter().all(|(name, value)| own[name] == **value));
        let mut all: Vec<_> = all.collect();
        all.sort_by_key(|own| own["no"].as_i64());
        all
    }

    fn text(&self, id: &Value) -> Value {
        id.as_str()
            .map_or(Value::Null, |id| json!(self.texts[id].clone()))
    }

    fn refer(&self, id: &Value) -> Value {
        id.as_str()
            .map_or(Value::Null, |id| json!(self.refs[id].clone()))
    }

    /// 並べ替えた値
    fn list(own: impl Iterator<Item = Value>) -> Value {
        let mut all: Vec<Value> = own.collect();
        all.sort_by_key(Value::to_string);
        json!(all)
    }

    /// `show` が返すもののうち、書き出しに同じものがあるはずの項目
    fn shown(&self, kind: &str, own: &Value) -> Value {
        let (id, version) = (&own["ref"], &own["version"]);
        // 下書きは、版を0とする
        let at = match version {
            Value::Null => json!(0),
            own => own.clone(),
        };
        let (made, last) = (&self.ops[word(&own["made_op"])], &own["updated_op"]);
        let mut common = json!({
            "state": own["state"], "rev": own["rev"],
            "updated_at": self.ops[word(last)]["at"],
        });
        if own.get("ai").is_some() {
            (common["ai"], common["external"]) = (own["ai"].clone(), own["external"].clone());
        }
        if own.get("title").is_some() {
            common["title"] = self.text(&own["title"]);
        }
        if own.get("summary").is_some() {
            common["summary"] = self.text(&own["summary"]);
        }
        let mut detail = match kind {
            "actor" => {
                // 最初の管理者は、自分を登録したことになる
                let by = Some(&made["by"]).filter(|by| *by != id);
                json!({"kind": own["kind"], "admin": own["admin"], "registered_by": by})
            }
            "project" => json!({"parent": own["parent"]}),
            _ => json!({"source": self.refer(&made["source"])}),
        };
        if own.get("owner").is_some() {
            detail["requester"] = own["requester"].clone();
            detail["owner"] = own["owner"].clone();
        }
        let projects = || {
            let all = self.find("project_link", &[("on", id)]);
            Self::list(all.iter().map(|own| own["project"].clone()))
        };
        let part = |kind: &str, of: &str| {
            let all = self.find(kind, &[(of, id), ("version", &at)]);
            assert_eq!(all.len(), 1, "{kind} {id} {at}");
            all[0].clone()
        };
        let texts = |detail: &mut Value, own: &Value, names: &[&str]| {
            for name in names {
                detail[name] = self.text(&own[name]);
            }
        };
        match kind {
            "goal" => {
                let own = part("goal_version", "goal");
                texts(&mut detail, &own, &["outcome", "scope", "out_of_scope"]);
                detail["projects"] = projects();
            }
            "task" => {
                let names = ["purpose", "scope", "out_of_scope", "integrate_into"];
                texts(&mut detail, &part("task_version", "task"), &names);
                if detail["scope"].is_null() && !version.is_null() {
                    detail["scope"] = "目的のとおり".into();
                }
                let all = self.find("task_version_condition", &[("task", id), ("version", &at)]);
                let all = all
                    .iter()
                    .map(|own| json!({"id": own["condition"], "text": self.text(&own["text"])}));
                detail["conditions"] = json!(all.collect::<Vec<_>>());
                let all = self.find("task_input", &[("task", id), ("version", &at)]);
                let all = all.iter().map(|own| self.refer(&own["ref"]));
                detail["inputs"] = json!(all.collect::<Vec<_>>());
                for name in ["assignee", "parent"] {
                    detail[name] = own[name].clone();
                }
                let all = self.find("task_goal", &[("task", id)]);
                detail["goals"] = Self::list(all.iter().map(|own| own["goal"].clone()));
                let all = self.find("run", &[("task", id)]);
                detail["runs"] = Self::list(all.iter().map(|own| own["ref"].clone()));
                detail["projects"] = projects();
            }
            "run" => {
                detail["ended_at"] = own["ended_at"].clone();
                detail["executor"] = own["executor"].clone();
            }
            "report" => {
                texts(&mut detail, own, &["body", "checked", "unchecked"]);
                for name in ["run", "result", "executor", "corrects", "corrected_by"] {
                    detail[name] = own[name].clone();
                }
                // 条件の並びの順は、作業の側にある
                let (task, at) = (&own["task"], &own["task_version"]);
                let of = [("task", task), ("version", at)];
                let listed = self.find("task_version_condition", &of);
                let checks = self.find("report_check", &[("report", id)]);
                let checks = listed.iter().filter_map(|own| {
                    let mut all = checks.iter();
                    let one = all.find(|one| one["condition"] == own["condition"])?;
                    assert_eq!((&one["task"], &one["task_version"]), (task, at));
                    Some(json!({
                        "condition": one["condition"], "text": self.text(&own["text"]),
                        "result": one["result"], "how": self.text(&one["how"]),
                    }))
                });
                detail["checks"] = json!(checks.collect::<Vec<_>>());
                let all = self.find("report_artifact", &[("report", id)]);
                let all = all
                    .iter()
                    .map(|own| json!(format!("{}@{}", word(&own["artifact"]), own["version"])));
                detail["artifacts"] = json!(all.collect::<Vec<_>>());
            }
            "doc" => {
                texts(&mut detail, &part("doc_version", "doc"), &["body", "note"]);
                detail["projects"] = projects();
            }
            "artifact" => {
                let version = part("artifact_version", "artifact");
                texts(&mut detail, &version, &["place", "digest"]);
                detail["kind"] = self.text(&own["kind"]);
                detail["made_by"] = version["made_by"].clone();
            }
            _ => {}
        }
        common["detail"] = detail;
        common
    }
}

fn word(own: &Value) -> &str {
    own.as_str().unwrap()
}

/// `wanted` にある項目だけを、`got` から取り出す
fn same_items(got: &Value, wanted: &Value, what: &str) {
    for (name, wanted) in wanted.as_object().unwrap() {
        let got = match (&got[name], name.as_str()) {
            (Value::Object(_), "detail") => {
                same_items(&got[name], wanted, what);
                continue;
            }
            (Value::Array(all), "goals" | "runs" | "projects") => Book::list(all.iter().cloned()),
            (Value::Array(all), "inputs") => {
                json!(all.iter().map(|own| own["ref"].clone()).collect::<Vec<_>>())
            }
            (own, _) => own.clone(),
        };
        assert_eq!(got, *wanted, "{what} {name}");
    }
}

/// 例の世界を書き出す
fn exported(place: &Place) -> Book {
    World::full(place);
    let person = reference("U");
    let args = ["--as", person.as_str(), "--to", "all.jsonl"];
    let own = place.with(&HUMAN).ok("export", &args, None)["data"].take();
    let text = fs::read_to_string(place.dir.join("all.jsonl")).unwrap();
    assert_eq!(own["bytes"], text.len());
    Book::open(&text)
}

#[test]
fn wmh_41_exports_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    fs::create_dir(place.dir.join("外付けの保存場所")).unwrap();
    fs::create_dir(place.dir.join("work")).unwrap();
    for name in ["export.by-agent", "export.ok"] {
        let example = contract(&format!("wmh-io/examples/{name}.json"));
        let env = example["env"]["WMH_FOR"].as_str().unwrap();
        let argv = example["argv"].as_array().unwrap()[1..].iter();
        let argv: Vec<&str> = argv.map(word).collect();
        let input = example["input"].to_string();
        let caller = place.with(&[("WMH_FOR", env)]);
        let mut got = caller.reply("export", &argv, Some(&input));
        let mut wanted = example["stdout"].clone();
        // 文は、この製品のもの。大きさ、照合値、時刻、対象の数は、この世界のもの
        for own in [&mut got, &mut wanted] {
            match own["ok"] == true {
                true => {
                    for name in ["at", "bytes", "sha256", "objects"] {
                        assert!(!own["data"][name].is_null());
                        own["data"][name] = Value::Null;
                    }
                }
                false => own["error"]["message"] = Value::Null,
            }
        }
        assert_eq!(got, wanted, "{name}");
        let to = place.dir.join(example["input"]["to"].as_str().unwrap());
        assert_eq!(to.exists(), name == "export.ok");
    }
    let refuse = |args: &[&str], code: &str| {
        let person = reference("U");
        let args = [&["--as", &person], args].concat();
        place.with(&HUMAN).refused("export", &args, None, code);
    };
    refuse(&[], "invalid_input");
    refuse(&["--to", " "], "invalid_input");
    refuse(&["--to", "new.jsonl", "--dry-run"], "unsupported");
    // 別の名前を渡せば通るので、入力の誤りとして断る。どの項目を直すかも示す
    for to in ["work", "work/all.jsonl"] {
        fs::write(place.dir.join("work/all.jsonl"), "人のファイル").unwrap();
        let person = reference("U");
        let args = ["--as", &person, "--to", to];
        let human = place.with(&HUMAN);
        let error = human.refused("export", &args, None, "invalid_input");
        assert_eq!(
            (&error["rule"], &error["missing"][0]["field"]),
            (&Value::Null, &json!("to"))
        );
        let left = fs::read_to_string(place.dir.join("work/all.jsonl")).unwrap();
        assert_eq!(left, "人のファイル");
    }
    refuse(&["--to", "none/all.jsonl"], "unavailable");
    let key = ["sk-", "proj-", &"Ab3dE6gH9k".repeat(5)].concat();
    refuse(&["--to", &format!("{key}.jsonl")], "blocked");
}

/// 書き出したファイルだけから、`show` と同じ内容を組み立てられる
#[test]
fn an_export_alone_tells_what_show_tells() {
    let place = Place::new();
    let book = exported(&place);
    let (human, person) = (place.with(&HUMAN), reference("U"));
    let mut count = 0;
    for kind in [
        "actor", "project", "goal", "question", "task", "run", "report", "artifact", "doc",
    ] {
        assert!(!book.of(kind).is_empty(), "{kind}");
        for own in book.of(kind) {
            let id = word(&own["ref"]);
            let got = human.ok("show", &[id, "--as", &person], None);
            same_items(&got["data"]["items"][0], &book.shown(kind, own), id);
            count += 1;
        }
    }
    assert_eq!(book.of("export")[0]["objects"], count);
}

/// 表のすべての行と、すべての文章が入る。ほかの行を指すIDは、必ず、その行がある
#[test]
fn nothing_is_left_out_of_an_export() {
    let place = Place::new();
    let book = exported(&place);
    let conn = Connection::open(place.db()).unwrap();
    let mut bodies: Vec<(String, String)> = {
        let mut all = conn.prepare("SELECT id, body FROM texts").unwrap();
        let all = all.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        all.unwrap().map(Result::unwrap).collect()
    };
    bodies.sort();
    assert_eq!(bodies, book.texts.clone().into_iter().collect::<Vec<_>>());
    // 書き出さない表のほかの、行の数
    let sql = "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT IN
               ('meta', 'notes', 'requests', 'troubles', 'backup_info', 'unsaid', 'erasing',
                'unpacked')";
    let names: Vec<String> = {
        let mut all = conn.prepare(sql).unwrap();
        let all = all.query_map([], |row| row.get(0)).unwrap();
        all.map(Result::unwrap).collect()
    };
    let count = |name: &String| -> usize {
        let sql = format!("SELECT count(*) FROM {name}");
        conn.query_row(&sql, [], |row| row.get(0)).unwrap()
    };
    let rows: usize = names.iter().map(count).sum();
    assert_eq!(rows, book.all.values().map(Vec::len).sum::<usize>() - 2);

    let ids = |kind: &str, name: &str| -> BTreeSet<&str> {
        let all = book.of(kind).iter();
        all.map(|own| word(&own[name])).collect()
    };
    let objects: BTreeSet<&str> = book
        .all
        .values()
        .flatten()
        .filter_map(|own| own["ref"].as_str())
        .filter(|own| own.starts_with("wmh:"))
        .collect();
    // `*` の付いた項目は、文章のID
    let text = include_str!("../../../docs/export.md");
    let starred = |kind: &str| -> Vec<&str> {
        let row = text
            .lines()
            .find(|own| own.starts_with(&format!("| `{kind}` |")));
        let all = row.unwrap().split("`\\*").map(|own| own.rsplit('`').next());
        let mut all: Vec<&str> = all.map(Option::unwrap).collect();
        all.pop();
        all
    };
    let (ops, refs) = (ids("op", "op"), ids("ref", "id"));
    let mut seen = 0;
    for (kind, all) in &book.all {
        if ["export", "end"].contains(&kind.as_str()) {
            continue;
        }
        let texts = starred(kind);
        for own in all {
            for (name, value) in own.as_object().unwrap() {
                let Some(value) = value.as_str() else {
                    continue;
                };
                let known = match name.as_str() {
                    // 参照の `to` は、WMHの外も、もうない版も指せる
                    "type" | "field" | "text" | "to" if ["text", "ref"].contains(&&**kind) => {
                        continue;
                    }
                    "op" | "made_op" | "updated_op" | "ended_op" | "returned_op" => {
                        ops.contains(value)
                    }
                    "source" | "integrated" => refs.contains(value),
                    "ref" if !value.starts_with("wmh:") => refs.contains(value),
                    name if texts.contains(&name) => book.texts.contains_key(value),
                    _ if value.starts_with("wmh:") => objects.contains(value),
                    _ => continue,
                };
                assert!(known, "{kind} {name} {value}");
                seen += 1;
            }
        }
    }
    assert!(seen > 1000, "{seen}");
}
