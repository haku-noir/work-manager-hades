//! 人向けの表示。約束の形の返事から、読むのに要るものを選んで作る。
//!
//! 一覧は1件を1〜2行にし、空の項目は書かない。省いたものは `--json` で見られる。人が書いた文は、行の終わりか、
//! 字下げした次の行に置く。文の中身で、後ろに続く参照や番号に見せかけられないようにするため。

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::ops::{Operation, Run};
use crate::reply::{Aside, Reply, kind_of};

/// 省いた項目の見方
const REST: &str = "（省いた項目は --json で見られる）";
/// 項目を並べる順。ここにないものは、後に名前の順で並べる
const ORDER: &[&str] = &[
    // 種類と中身
    "no",
    "id",
    "code",
    "choice",
    "answer",
    "text",
    "reason",
    "at",
    "type",
    "ref",
    "field",
    "kind",
    "right",
    "from",
    "to",
    "result",
    "task",
    "run",
    "outcome",
    "purpose",
    "body",
    "conditions",
    "criteria",
    "options",
    "recommended",
    "recommended_reason",
    "answers",
    "conclusion",
    "checked",
    "unchecked",
    "checks",
    "artifacts",
    "place",
    "digest",
    "scope",
    "out_of_scope",
    "inputs",
    "targets",
    "evidence",
    "integrate_into",
    // 今の様子
    "report_in_review",
    "returned",
    "acceptance",
    "achievement",
    "report",
    "waits",
    "needs_review",
    "open_questions",
    "my_rights",
    // 結び付き
    "parent",
    "parents",
    "children",
    "depends_on",
    "goals",
    "projects",
    "links",
    "related",
    "runs",
    // 人と時刻
    "assignee",
    "deciders",
    "acceptors",
    "executor",
    "requester",
    "owner",
    "created_by",
    "actor",
    "decided_by",
    "recorded_by",
];
/// 左の項目が、右の項目と同じ人なら、繰り返さない
const SAME: [(&str, &str); 4] = [
    ("owner", "requester"),
    ("created_by", "requester"),
    ("decided_by", "actor"),
    ("recorded_by", "decided_by"),
];
/// 項目の中心になる文
const LEADS: [&str; 4] = ["title", "label", "text", "message"];
/// 文と同じ行に並べる、短い値の数
const FEW: usize = 3;

/// 操作の返事の本文。人向けの形を持たない操作では `None`
pub fn body(operation: &Operation, reply: &Reply) -> Option<String> {
    let (data, tried) = (&reply.data, reply.tried);
    let mut page = Page::default();
    let all = |name: &str| data[name].as_array().map_or(&[][..], Vec::as_slice);
    match operation.name {
        "list" | "actor list" | "project list" | "find" => {
            all("items").iter().for_each(|own| page.head(own));
            page.none("当てはまるものはない");
        }
        "resolve" => all("items").iter().for_each(|own| page.head(own)),
        "show" => all("items").iter().for_each(|own| page.opened(own)),
        "brief" => page.brief(data),
        "links" => {
            all("items").iter().for_each(|own| page.link(own));
            page.none("使っているものはない");
        }
        "grant list" => {
            all("grants").iter().for_each(|own| page.grant(own));
            page.none("任せたものはない");
        }
        "inbox" => {
            all("items").iter().for_each(|own| page.turn(own));
            page.none("自分の番のものはない");
            page.groups(all("items"));
        }
        "next" => {
            for own in all("tasks") {
                let aside = own["ref"].as_str().and_then(|own| reply.asides.get(own));
                page.task(own, aside.unwrap_or(&Aside::default()));
            }
            all("goals").iter().for_each(|own| page.goal(own));
            page.none(
                "担当の作業も、次の手を待つ目標もない\n\
                 任せた作業の様子は、wmh list task --goal <目標> か、wmh list task --assignee <相手> で見られる",
            );
        }
        "history" => {
            all("events").iter().for_each(|own| page.past(own));
            page.none("履歴はない");
        }
        "changes" => {
            all("items").iter().for_each(|own| page.item(0, own));
            page.none("変わったものはない");
        }
        _ if matches!(operation.run, Run::Change(_) | Run::ChangeEach(_)) => {
            page.changed(data, tried);
            return Some(page.out);
        }
        _ => return None,
    }
    let shown = page.some;
    page.restricted(
        all("restricted"),
        operation.flags.contains(&"show_restricted"),
    );
    if let Some(position) = data["position"].as_str() {
        page.line(0, &format!("position: {position}"));
    }
    if shown {
        page.line(0, REST);
    }
    Some(page.out)
}

#[derive(Default)]
struct Page {
    out: String,
    /// 1件でも書いたか
    some: bool,
}

impl Page {
    fn line(&mut self, depth: usize, text: &str) {
        let line = "  ".repeat(depth) + text;
        self.out += line.trim_end();
        self.out.push('\n');
    }

    /// 短い値の行。値がなければ書かない
    fn row(&mut self, depth: usize, all: &[String]) {
        if !all.is_empty() {
            self.line(depth, &all.join("  "));
        }
    }

    /// 1件も書いていなければ、そのことを書く
    fn none(&mut self, text: &str) {
        if !self.some {
            self.line(0, text);
        }
    }

    /// 1件の始めの行と、短い値の行。`last` は、その行の終わりに置く文
    fn entry(&mut self, first: &str, title: &Value, words: Vec<String>, last: Option<String>) {
        self.some = true;
        let title = title.as_str().map_or("（題なし）".into(), one_line);
        self.line(0, &format!("{first}  {title}"));
        self.row(1, &Vec::from_iter(words.into_iter().chain(last)));
    }

    /// 送れずに伏せた項目の名前
    fn hidden(&mut self, own: &Value) {
        self.hidden_at(1, &own["hidden"]);
    }

    fn hidden_at(&mut self, depth: usize, names: &Value) {
        let names = names.as_array().into_iter().flatten();
        let names: Vec<&str> = names.filter_map(Value::as_str).collect();
        if !names.is_empty() {
            self.line(depth, &format!("送れずに伏せた項目: {}", names.join("、")));
        }
    }

    /// 見出し。開けなかったものは、参照と、その理由だけ
    fn head(&mut self, own: &Value) {
        let status = own["status"].as_str().unwrap_or("ok");
        if own["state"].is_null() {
            self.some = true;
            let why = match status {
                "withheld" => "送れない",
                "not_found" => "存在しない",
                "foreign" => "ほかの製品のもの",
                "unavailable" => "今は返せない",
                _ => "開けない",
            };
            let on = own["ref"].as_str().map_or(String::new(), one_line);
            return self.line(0, &format!("{why}（{status}）  {on}"));
        }
        let first = [&own["state"], &own["actor_kind"]];
        let first = Vec::from_iter(first.into_iter().filter_map(Value::as_str)).join(" ");
        let mut all = words(own, &["ref", "rev"]);
        let named = own["ref"].as_str().is_some_and(|own| own.contains('@'));
        if own["changed"] == true {
            all.extend(words(own, &["version", "current_version"]));
        } else if !named {
            all.extend(words(own, &["version"]));
        }
        if status != "ok" {
            all.push(format!("status: {status}"));
        }
        all.extend(words(own, &["via", "replaced_by", "ai", "external"]));
        let hit = &own["hit"];
        all.extend(words(hit, &["field"]));
        let excerpt = hit["excerpt"]
            .as_str()
            .filter(|_| hit["field"] != "title")
            .map(|own| format!("excerpt: {}", one_line(own)));
        self.entry(&first, &own["title"], all, excerpt);
    }

    /// 開いた対象
    fn opened(&mut self, own: &Value) {
        if self.some {
            self.out.push('\n');
        }
        self.head(own);
        self.hidden(own);
        let Some(detail) = own["detail"].as_object() else {
            return;
        };
        if !is_empty("summary", &own["summary"]) {
            self.field(1, "summary", &own["summary"]);
        }
        for (name, value) in ordered(detail) {
            self.field(1, name, value);
        }
        self.field(1, "updated_at", &own["updated_at"]);
    }

    fn brief(&mut self, own: &Value) {
        let state = own["state"].as_str().unwrap_or_default();
        let sections = &own["sections"];
        let mut all = words(own, &["ref", "rev", "ai", "external"]);
        if own["changed"] == true {
            all.push("changed: はい".into());
        }
        self.entry(state, &sections["title"]["text"], all, None);
        self.hidden(own);
        let Some(sections) = sections.as_object() else {
            return;
        };
        if let Some(summary) = sections.get("summary") {
            self.section("summary", summary);
        }
        for (name, own) in ordered(sections) {
            if !["title", "summary"].contains(&name) {
                self.section(name, own);
            }
        }
    }

    fn section(&mut self, name: &str, own: &Value) {
        let own = own.get("text").unwrap_or(&own["items"]);
        if !is_empty(name, own) {
            self.field(1, name, own);
        }
    }

    fn link(&mut self, own: &Value) {
        let mut all = words(own, &["ref", "role", "to"]);
        if own["match"] != "object" {
            all.extend(words(own, &["match"]));
        }
        all.extend(words(own, &["other_version", "ai", "external"]));
        self.entry(
            own["state"].as_str().unwrap_or("-"),
            &own["title"],
            all,
            None,
        );
        self.hidden(own);
    }

    fn grant(&mut self, own: &Value) {
        self.some = true;
        let part = |name: &str| own[name].as_str().unwrap_or_default();
        self.line(0, &format!("{}  {}", part("right"), part("target")));
        let names = ["id", "from", "to", "may_delegate", "on_behalf_of", "proxy"];
        let mut all = words(own, &names);
        if own["effective"] == false {
            all.push("effective: いいえ".into());
        }
        self.row(1, &all);
    }

    /// 履歴の1件。任せた権利と、取り消した権利は、何を誰にかを、1行にする
    fn past(&mut self, own: &Value) {
        let mut rest = own.clone();
        let grant = rest.as_object_mut().and_then(|own| own.remove("grant"));
        self.item(0, &rest);
        if let Some(grant) = grant {
            let head = match own["from"].is_null() {
                true => "任せた",
                false => "取り消した",
            };
            let names = ["right", "to", "may_delegate", "on_behalf_of"];
            self.line(1, &format!("{head}: {}", words(&grant, &names).join("  ")));
        }
    }

    /// 自分の番のもの
    fn turn(&mut self, own: &Value) {
        let kind = own["kind"].as_str().unwrap_or_default();
        let what = match kind {
            "question_decide" => "問いに決める",
            "question_answer" => "問いに答える",
            "question_judge" => "答えで足りるかを決める",
            "task_review" => "報告を受け入れるか決める",
            "goal_judge" => "目標の達成を決める",
            "proxy_review" => "代わりの記録を確かめる",
            _ => "確かめる",
        };
        let names = [
            "ref",
            "rev",
            "from",
            "since",
            "record",
            "source",
            "person_only",
            "target_changed",
            "own_result",
            "old_version",
            "group",
        ];
        // 操作IDは、ほかの表示では省く。代理の記録では、元の発言をたどるときに要る
        let last = ["judgment", "op"].map(|name| Some(format!("{name}: {}", own[name].as_str()?)));
        let last: Vec<String> = last.into_iter().flatten().collect();
        self.entry(
            &format!("{what}（{kind}）"),
            &own["title"],
            words(own, &names),
            (!last.is_empty()).then(|| last.join("  ")),
        );
        // 日本語の見出しやパスを含む参照は、ほかの値と同じ行に並べない
        if let (Some(source), None) = (own["source"].as_str(), word("source", &own["source"])) {
            self.line(1, &format!("source: {}", one_line(source)));
        }
        self.hidden(own);
    }

    /// 同じ組の問いが並んでいれば、まとめて開く書き方
    fn groups(&mut self, all: &[Value]) {
        let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for own in all {
            if let (Some(group), Some(on)) = (own["group"].as_str(), own["ref"].as_str()) {
                groups.entry(group).or_default().push(on);
            }
        }
        for own in groups.values().filter(|own| own.len() > 1) {
            let all = own.join(" ");
            self.line(0, &format!("同じ組の問いを、まとめて開く: wmh show {all}"));
        }
    }

    /// 担当の作業と、始められない理由。読んでいる人の実行が動いていれば、理由でなく、作業中と示す
    fn task(&mut self, own: &Value, aside: &Aside) {
        let state = own["state"].as_str().unwrap_or("-");
        let start = if own["can_start"] == true {
            "はい"
        } else {
            "いいえ"
        };
        let mut all = words(own, &["ref", "rev"]);
        if !aside.working {
            all.push(format!("can_start: {start}"));
        }
        all.extend(words(own, &["returned"]));
        let reasons = own["reasons"].as_array().into_iter().flatten();
        let reasons = reasons.filter(|own| !(aside.working && own["code"] == "running"));
        let reasons = Vec::from_iter(reasons);
        // 理由に出ている問いは、繰り返さない
        let told = |on: &&String| !reasons.iter().any(|own| own["ref"] == on.as_str());
        let asked: Vec<&str> = aside
            .questions
            .iter()
            .filter(told)
            .map(|own| &own[..])
            .collect();
        let mut reasons = reasons.iter().map(|own| {
            let on = own["ref"].as_str().map(|on| format!("on: {on}  "));
            let why = own["message"].as_str().map(one_line);
            format!(
                "{}reason: {}",
                on.unwrap_or_default(),
                why.unwrap_or_default()
            )
        });
        let working = own["ref"].as_str().filter(|_| aside.working);
        let working = working.map(|on| {
            let on = on.split('@').next().unwrap_or(on);
            format!("作業中。終わったら、wmh run report {on} で報告する")
        });
        let first = working.or_else(|| reasons.next());
        self.entry(state, &own["title"], all, first);
        if !asked.is_empty() {
            self.line(1, &format!("答えを待っている問い: {}", asked.join("、")));
        }
        reasons.for_each(|own| self.line(1, &own));
        self.hidden(own);
        if !is_empty("needs_review", &own["needs_review"]) {
            self.field(1, "needs_review", &own["needs_review"]);
        }
    }

    /// 次の手を待つ目標
    fn goal(&mut self, own: &Value) {
        let why = own["message"].as_str();
        let why = why.map(|own| format!("reason: {}", one_line(own)));
        self.entry("目標", &own["title"], words(own, &["ref", "rev"]), why);
        self.hidden(own);
    }

    /// 変えたもの。次に使う参照と更新番号が、1件ごとに1行で分かるようにする
    fn changed(&mut self, data: &Value, tried: bool) {
        for own in data["items"].as_array().into_iter().flatten() {
            self.some = true;
            let made = match (own["made"] == true, tried) {
                (true, false) => "作った",
                (false, false) => "変えた",
                (true, true) => "作る",
                (false, true) => "変える",
            };
            // これから作るもののIDは、保存するときに変わるので示さない
            let all = match own["ref"].as_str().filter(|_| made == "作る") {
                Some(on) => format!("{}  {}", kind_of(on), words(own, &["state"]).join("  ")),
                None => words(own, &["ref", "state", "rev"]).join("  "),
            };
            self.line(0, &format!("{made}  {all}"));
        }
        self.none("変わったものはない");
        if let Some(grant) = data["grant"].as_str() {
            let grant = if tried { "作る" } else { grant };
            self.line(0, &format!("grant: {grant}"));
        }
        if tried {
            let mut items = data["items"].as_array().into_iter().flatten();
            if !data["grant"].is_null() || items.any(|own| own["made"] == true) {
                self.line(0, "作るもののIDは、保存するときに決まる");
            }
            self.line(
                0,
                "試しただけで、保存していない。--dry-run を外すと保存する",
            );
        }
    }

    /// 制限があるので、題を出さずに分けたもの
    fn restricted(&mut self, all: &[Value], can_show: bool) {
        if all.is_empty() {
            return;
        }
        let how = match can_show {
            true => "。--show-restricted を付けると、題も出る",
            false => "",
        };
        self.line(0, &format!("制限があり、題を出していないもの{how}:"));
        for own in all {
            self.row(1, &words(own, &["ref", "ai"]));
        }
    }

    /// 1項目。短い値は1行に、長い文は字下げして、並びは1件ずつ書く
    fn field(&mut self, depth: usize, name: &str, own: &Value) {
        if let Some(word) = word(name, own) {
            return self.line(depth, &format!("{name}: {word}"));
        }
        match own {
            // 選んだ案は、番号と名前を1行にする
            Value::Object(all) if name == "choice" => {
                let part = |name: &str| all.get(name).map(Value::to_string).unwrap_or_default();
                let label = all.get("label").and_then(Value::as_str);
                let label = label.map(one_line).unwrap_or_default();
                self.line(depth, &format!("{name}: {}  {label}", part("no")));
            }
            Value::String(text) => self.text(depth, name, text),
            Value::Array(all) => {
                self.line(depth, &format!("{name}:"));
                all.iter().for_each(|own| self.item(depth + 1, own));
            }
            Value::Object(all) => {
                self.line(depth, &format!("{name}:"));
                for (name, own) in ordered(all) {
                    self.field(depth + 1, name, own);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, depth: usize, head: &str, text: &str) {
        let text = text.trim_end();
        if !text.contains('\n') {
            return self.line(depth, &format!("{head}: {text}"));
        }
        self.line(depth, &format!("{head}:"));
        text.lines().for_each(|own| self.line(depth + 2, own));
    }

    /// 並びの1件
    fn item(&mut self, depth: usize, own: &Value) {
        self.some = true;
        let Value::Object(own) = own else {
            let text = word("", own).or_else(|| own.as_str().map(one_line));
            return self.line(depth, &format!("- {}", text.unwrap_or_default()));
        };
        let lead = LEADS.iter().find_map(|name| {
            let text = own.get(*name)?.as_str()?;
            Some((*name, text))
        });
        let (mut short, mut long) = (Vec::new(), Vec::new());
        for (name, value) in ordered(own) {
            match word(name, value) {
                _ if name == "hidden" => {}
                _ if lead.is_some_and(|own| own.0 == name) => {}
                Some(word) => short.push(format!("{name}: {word}")),
                None => long.push((name, value)),
            }
        }
        match lead {
            Some((name, text)) if short.len() <= FEW && !text.trim_end().contains('\n') => {
                short.push(format!("{name}: {}", text.trim_end()));
                self.line(depth, &format!("- {}", short.join("  ")));
            }
            Some((name, text)) => {
                self.text(depth, &format!("- {name}"), text);
                self.row(depth + 1, &short);
            }
            None => self.line(depth, &format!("- {}", short.join("  "))),
        }
        for (name, own) in long {
            self.field(depth + 1, name, own);
        }
        self.hidden_at(depth + 1, own.get("hidden").unwrap_or(&Value::Null));
    }
}

/// 書く項目を、読む順に
fn ordered(own: &Map<String, Value>) -> Vec<(&str, &Value)> {
    let place = |name: &str| ORDER.iter().position(|own| *own == name);
    let all = own.iter().map(|(name, own)| (name.as_str(), own));
    let same = |name: &str| {
        let mut all = SAME.iter().filter(|pair| pair.0 == name);
        all.any(|pair| own.get(pair.1) == own.get(name))
    };
    let all = all.filter(|(name, own)| !is_empty(name, own) && !same(name));
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|(name, _)| place(name).unwrap_or(ORDER.len()));
    all
}

/// 書かない項目か。空のもの、決まった初めの値のままのもの、記録をたどるときだけ使うもの
fn is_empty(name: &str, own: &Value) -> bool {
    match own {
        _ if ["op", "channel"].contains(&name) => true,
        Value::Null | Value::Bool(false) => true,
        Value::String(own) => own.is_empty() || name == "external" && own == "none",
        Value::Array(own) => own.is_empty(),
        Value::Object(all) if name == "ai" => all["all"] == "allow" && is_empty("", &all["except"]),
        Value::Object(own) => own.is_empty(),
        _ => false,
    }
}

/// 空でないものを、`名前: 値` にする
fn words(own: &Value, names: &[&str]) -> Vec<String> {
    let all = names.iter().filter(|name| !is_empty(name, &own[**name]));
    all.filter_map(|name| Some(format!("{name}: {}", word(name, &own[*name])?)))
        .collect()
}

/// ほかの値と同じ行に並べてよい値。参照、番号、記号、日時など。人の書いた文は、行を分ける
fn word(name: &str, own: &Value) -> Option<String> {
    match own {
        Value::Bool(own) => Some(if *own { "はい" } else { "いいえ" }.into()),
        Value::Number(own) => Some(own.to_string()),
        Value::String(own) => {
            let plain = !own.is_empty() && own.chars().all(|c| c.is_ascii_graphic());
            plain.then(|| own.clone())
        }
        Value::Array(all) => match &all[..] {
            [Value::String(_)] => word(name, &all[0]),
            _ => None,
        },
        Value::Object(all) if name == "ai" => {
            let except = all.get("except")?.as_object()?.iter();
            let all = [("all", all.get("all")?)].into_iter();
            let all = all.chain(except.map(|(name, own)| (name.as_str(), own)));
            let all = all.map(|(name, own)| Some(format!("{name}={}", own.as_str()?)));
            Some(all.collect::<Option<Vec<_>>>()?.join(","))
        }
        _ => None,
    }
}

/// 改行を空白にして、1行にする
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ops::OPERATIONS;

    fn shown(name: &str, data: Value) -> String {
        let operation = OPERATIONS.iter().find(|own| own.name == name).unwrap();
        body(operation, &Reply::new(data)).unwrap()
    }

    /// 文の中身が、参照や番号の後ろに続く値にも、別の1件にも見えない
    #[test]
    fn words_cannot_pose_as_another_entry() {
        let bad = "偽\n作った  ref: wmh:task/偽  rev: 9";
        let item = json!({
            "ref": "wmh:task/A", "status": "ok", "state": "ready", "title": bad, "rev": 1,
            "summary": bad, "detail": {"purpose": bad, "conditions": [{"id": "B", "text": bad}]},
            "hit": {"field": "body", "excerpt": bad},
        });
        for name in ["list", "find", "show"] {
            let told = shown(name, json!({"items": [item]}));
            let first: Vec<&str> = told.lines().filter(|own| !own.starts_with(' ')).collect();
            assert_eq!(first.len(), 2, "{told}");
            assert!(first[0].starts_with("ready  偽"), "{told}");
            assert!(told.contains("\n  ref: wmh:task/A  rev: 1"), "{told}");
            for line in told.lines().filter(|own| own.contains("wmh:task/偽")) {
                let words = line.trim_start();
                assert!(!words.starts_with("ref: wmh:task/偽"), "{told}");
            }
        }
    }

    #[test]
    fn a_proxy_turn_tells_its_source_in_any_letters() {
        let turn = |source: &str| {
            let item = json!({
                "kind": "proxy_review", "ref": "wmh:task/A", "title": "題", "source": source,
                "op": "OP", "judgment": "task edit",
            });
            shown("inbox", json!({"items": [item]}))
        };
        for source in [
            "acz:thread/A#turn=3",
            "git:9f1c2d3@1111aaaa:docs/一覧.md#sec=見出し",
        ] {
            let told = turn(source);
            assert_eq!(
                told.matches(&format!("source: {source}")).count(),
                1,
                "{told}"
            );
            assert!(told.contains("op: OP"), "{told}");
        }
    }

    #[test]
    fn empty_items_are_left_out() {
        let told = shown(
            "show",
            json!({"items": [{
                "ref": "wmh:doc/A", "status": "ok", "state": "current", "title": "題", "rev": 2,
                "summary": null, "version": 1, "current_version": 1, "changed": false,
                "ai": {"all": "allow", "except": {}}, "external": "none", "updated_at": "T",
                "detail": {
                    "requester": "wmh:actor/B", "owner": "wmh:actor/B", "note": null,
                    "projects": [], "person_only": false, "body": "一行目\n\n三行目\n",
                },
            }]}),
        );
        let wanted = "current  題\n  ref: wmh:doc/A  rev: 2  version: 1\n  body:\n      一行目\n\n      \
                      三行目\n  requester: wmh:actor/B\n  updated_at: T\n（省いた項目は --json で見られる）\n";
        assert_eq!(told, wanted);
    }
}
