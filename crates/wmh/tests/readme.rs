//! `README.md` の「使い始める」を、書いてあるとおりに流す。`<自分>` などは、読む人と同じに、前の出力から
//! 埋める。

mod common;

use std::collections::BTreeMap;
use std::fs;

use common::Place;

/// `lang` の囲みの中身を、上から順に
fn blocks<'a>(text: &'a str, lang: &str) -> Vec<&'a str> {
    let mut parts = text.split("```");
    let mut all = Vec::new();
    while let (Some(_), Some(own)) = (parts.next(), parts.next()) {
        let (head, body) = own.split_once('\n').unwrap();
        if head == lang {
            all.push(body);
        }
    }
    all
}

#[test]
fn the_first_steps_work_as_written() {
    let readme = include_str!("../../../README.md");
    let place = Place::new();
    // 書いてあるとおり、記録と設定の両方を、別の場所にする
    let human = place.with(&[
        ("WMH_DATA", &place.path("wmh-try/data")),
        ("WMH_CONFIG", &place.path("wmh-try/config")),
    ]);
    let mut known: BTreeMap<&str, String> = BTreeMap::new();
    let fill = |text: &str, known: &BTreeMap<&str, String>| {
        let mut text = text.to_owned();
        for (name, value) in known {
            text = text.replace(name, value);
        }
        text
    };
    let [input] = blocks(readme, "json")[..] else {
        panic!("JSONの例は一つ");
    };
    let blocks = blocks(readme, "sh");
    let lines = blocks.iter().flat_map(|own| own.lines());
    let mut done = Vec::new();
    for line in lines.filter(|own| own.starts_with("wmh ")) {
        let line = fill(line, &known);
        assert!(!line.contains('<'), "前の出力から埋められない: {line}");
        let args: Vec<&str> = line.split(' ').skip(1).collect();
        if args.contains(&"task.json") {
            fs::write(place.dir.join("task.json"), fill(input, &known)).unwrap();
        }
        let out = human.run(&args, None);
        assert_eq!(out.code, 0, "{line}: {}", out.stderr);
        let find = |head: &str| {
            let mut lines = out.stdout.lines().map(str::trim);
            lines.find_map(|own| own.strip_prefix(head).map(str::to_owned))
        };
        let op = args[..2].join(" ");
        let learned: &[(&str, &str)] = match op.as_str() {
            "init --admin-name" => &[("<自分>", "admin: ")],
            "task add" => &[("<作業>", "ref: ")],
            "backup create" => &[("<控え>", "id: ")],
            _ if args[0] == "show" => &[("<報告>", "report_in_review: "), ("<更新番号>", "rev: ")],
            _ => &[],
        };
        for (name, head) in learned {
            known.insert(name, find(head).unwrap_or_else(|| panic!("{head} {line}")));
        }
        if op == "task accept" {
            assert_eq!(find("state: ").unwrap(), "done");
        }
        if op == "backup verify" {
            assert_eq!(find("good: ").unwrap(), "はい");
        }
        done.push(args[0].to_owned());
    }
    assert_eq!(
        done,
        [
            "init", "task", "next", "run", "inbox", "show", "task", "backup", "backup", "actor"
        ]
    );
    // ほかの場所には、何も作らない
    let mut left: Vec<_> = fs::read_dir(&place.dir)
        .unwrap()
        .map(|own| own.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["task.json", "wmh-try"]);
}
