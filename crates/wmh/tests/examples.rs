//! 約束の例（`contracts/wmh-io/examples/`）を、そのまま呼んで比べる。
//!
//! 文は、空でないことだけを見る。新しく作られるもののIDと、一時フォルダの場所は、比べる前にそろえる。

mod common;

use std::fs::{self, File};

use common::world::World;
use common::{Place, contract, no_codex};
use serde_json::{Value, json};

fn example(name: &str) -> Value {
    contract(&format!("wmh-io/examples/{name}.json"))
}

/// 例の中の文字を、すべての場所で置き換える
fn replaced(example: &Value, pairs: &[(&str, &str)]) -> Value {
    let mut text = example.to_string();
    for (from, to) in pairs {
        assert!(text.contains(from), "{from}");
        text = text.replace(from, to);
    }
    serde_json::from_str(&text).unwrap()
}

/// 例のとおりに呼ぶ。返事の形、終了コード、標準エラーは、いつも確かめる
fn play(place: &Place, example: &Value) -> Value {
    let env = example["env"].as_object().unwrap().iter();
    let env: Vec<_> = env
        .map(|(name, own)| (name.as_str(), own.as_str().unwrap()))
        .collect();
    let argv = example["argv"].as_array().unwrap()[1..].iter();
    let argv: Vec<&str> = argv.map(|own| own.as_str().unwrap()).collect();
    let input = Some(&example["input"]).filter(|own| !own.is_null());
    let input = input.map(Value::to_string);
    let op = example["op"].as_str().unwrap();
    place.with(&env).reply(op, &argv, input.as_deref())
}

/// 文と、作られたもののIDをそろえる
fn even(mut reply: Value) -> Value {
    let mask = |own: &mut Value| {
        assert_ne!(own.as_str().unwrap(), "");
        *own = Value::Null;
    };
    if let Some(error) = reply.get_mut("error") {
        mask(&mut error["message"]);
        let missing = error["missing"].as_array_mut().unwrap();
        missing.iter_mut().for_each(|own| mask(&mut own["message"]));
    }
    for warning in reply["warnings"].as_array_mut().into_iter().flatten() {
        mask(&mut warning["message"]);
    }
    let mut made = Vec::new();
    for item in reply["data"]["items"].as_array_mut().into_iter().flatten() {
        if item["made"] == true {
            made.push(item["ref"].clone());
            let own = item["ref"].as_str().unwrap();
            let (kind, id) = own.split_once('/').unwrap();
            let version = id.split_once('@').map(|(_, own)| own);
            item["ref"] = json!([kind, version]);
        }
    }
    for warning in reply["warnings"].as_array_mut().into_iter().flatten() {
        if made.contains(&warning["ref"]) {
            warning["ref"] = "作られたもの".into();
        }
    }
    if reply["data"]["admin"].is_string() {
        reply["data"]["admin"] = Value::Null;
    }
    reply
}

fn same(place: &Place, example: &Value) {
    let got = play(place, example);
    assert_eq!(
        even(got),
        even(example["stdout"].clone()),
        "{}",
        example["name"]
    );
}

#[test]
fn actors_match_the_examples() {
    for name in [
        "actor-list.ok",
        "actor-add.ok",
        "actor-edit.retire",
        // WMH-24
        "actor-edit.last-admin",
    ] {
        let place = Place::new();
        World::new(&place);
        same(&place, &example(name));
    }
}

#[test]
fn task_add_matches_the_examples() {
    let place = Place::new();
    let mut world = World::new(&place);
    world.tasks();
    // どれも断られるか、ほかの例に関わらない。WMH-33、40
    for name in [
        "task-add.no-actor",
        "task-add.no-title",
        "task-add.person-by-env",
        "task-add.other-actor",
        "task-add.value-file-unreadable",
        "task-add.draft",
        "task-add.child",
        "task-add.start",
    ] {
        same(&place, &example(name));
    }
}

/// 鍵を、ほかのプロセスが持ち続けている
#[test]
fn busy_matches_the_example() {
    let place = Place::new();
    World::new(&place);
    fs::create_dir_all(place.dir.join("conf")).unwrap();
    fs::write(place.dir.join("conf/wmh.toml"), "lock_wait_seconds = 0\n").unwrap();
    let lock = File::open(place.db().with_file_name("lock")).unwrap();
    lock.lock().unwrap();
    let mut example = example("task-add.busy");
    example["env"]["WMH_CONFIG"] = place.path("conf").into();
    same(&place, &example);
}

#[test]
fn init_matches_the_examples() {
    let place = Place::new();
    let ours = place.path("ours").replace('\\', "/");
    let other = place.path("other").replace('\\', "/");
    let made = replaced(&example("init.ok"), &[("D:/cosmos", &ours)]);
    let refused = replaced(
        &example("init.other-place"),
        &[("D:/cosmos", &other), ("E:/cosmos", &ours)],
    );
    same(&place, &made);
    same(&place, &refused);
    assert!(!place.dir.join("other").exists());
}

/// 文書はまだ開けないので、同じ公開範囲のTaskに替えて呼ぶ。対象の中身のほかを比べる（WMH-17、34、40）
#[test]
fn reading_for_ai_matches_the_examples() {
    let place = Place::new();
    let world = World::new(&place);
    let me = format!("wmh:actor/{}", world.actors[0].0);
    let person = place.with(&[("WMH_FOR", "human")]);
    let make = |ai: Value| {
        let task = json!({"title": "架空の題", "purpose": "目的", "conditions": ["条件"], "ready": true, "ai": ai});
        person.make("task add", &["--as", &me], task)
    };
    let (open, limited) = (make(json!({"all": "allow"})), make(no_codex()));
    let file = place.dir.join("run/thread-K/ai.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let written = |lines: &Value| {
        let lines = lines.as_array().unwrap().iter();
        lines.map(|own| format!("{own}\n")).collect::<String>()
    };
    for name in [
        "show.conversation-value",
        "show.conversation-value-failed",
        "show.no-value-file",
        "show.narrower-reader",
        "show.index-keeps-value-file",
        "show.other-reader",
    ] {
        let mut example = example(name);
        for (doc, task) in [
            ("wmh:doc/01QAP5DRJ0PYFMEZVD8D8HC5AV", &open),
            ("wmh:doc/01QAP54KK05PG9W7XCE7RJAZGE", &limited),
        ] {
            if example.to_string().contains(doc) {
                example = replaced(&example, &[(doc, task)]);
            }
        }
        let lines = &example["ai_file"];
        let unwritable = name.ends_with("failed");
        if !lines.is_null() {
            fs::write(&file, written(&lines["before"])).unwrap();
            set_readonly(&file, unwritable);
        }
        let without_contents = |mut reply: Value| {
            for item in reply["data"]["items"].as_array_mut().into_iter().flatten() {
                let keep = ["ref", "status", "ai", "external", "changed"];
                item.as_object_mut()
                    .unwrap()
                    .retain(|key, _| keep.contains(&key.as_str()));
            }
            even(reply)
        };
        let got = play(&place, &example);
        assert_eq!(
            without_contents(got),
            without_contents(example["stdout"].clone()),
            "{name}"
        );
        if !lines.is_null() {
            let read = fs::read_to_string(&file).unwrap();
            assert_eq!(read, written(&lines["after"]), "{name}");
            set_readonly(&file, false);
        }
    }
}

#[allow(
    clippy::permissions_set_readonly_false,
    reason = "試験が作ったファイルだけ"
)]
fn set_readonly(file: &std::path::Path, own: bool) {
    let mut permissions = fs::metadata(file).unwrap().permissions();
    permissions.set_readonly(own);
    fs::set_permissions(file, permissions).unwrap();
}

/// 開ける二つ（ProjectとActor）だけを頼み、例の同じ件と比べる
#[test]
fn project_and_actor_are_shown_as_in_the_example() {
    let place = Place::new();
    let mut world = World::new(&place);
    let project = format!("wmh:project/{}", world.project().0);
    let mut example = example("show.others");
    example["argv"].as_array_mut().unwrap().drain(2..5);
    example["stdout"]["data"]["items"]
        .as_array_mut()
        .unwrap()
        .drain(..3);
    same(&place, &example);

    // 結んだProjectは、Taskの側に出る
    let me = format!("wmh:actor/{}", world.actors[0].0);
    let task = json!({"title": "題", "projects": [project]});
    let own = place.with(&[]);
    let task = own.make("task add", &["--as", &me], task);
    let shown = own.ok("show", &[&task], None);
    let detail = &shown["data"]["items"][0]["detail"];
    assert_eq!(detail["projects"], json!([project]));
}

#[test]
fn projects_match_the_examples() {
    let place = Place::new();
    World::new(&place).project();
    for name in ["project-list.ok", "project-add.ok", "project-edit.ok"] {
        same(&place, &example(name));
    }
}

/// どの例も、同じ状態から一回だけ呼んだ結果なので、変える例ごとに、状態を作り直す
#[test]
fn tasks_match_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    for name in [
        // 断るものと、読むだけのもの。状態は変わらない
        "task-ready.missing",
        "task-take.unknown",
        "task-take.withheld",
        "task-depend.cancelled",
        "task-depend.withheld",
        "task-check.missing",
        "task-check.notes",
        // 互いに関わらないTaskを変えるもの
        "task-ready.ok",
        "task-reopen.ok",
        "task-wait.ok",
        "task-edit.definition",
    ] {
        same(&place, &example(name));
    }
    for name in [
        "task-take.ok",
        "task-depend.ok",
        "task-wait.clear",
        "task-edit.detach",
    ] {
        let place = Place::new();
        World::new(&place).tasks();
        same(&place, &example(name));
    }
}

/// `task check` は、文まで例と同じ
#[test]
fn task_check_says_what_the_examples_say() {
    let place = Place::new();
    World::new(&place).tasks();
    for name in ["task-check.missing", "task-check.notes"] {
        let example = example(name);
        assert_eq!(play(&place, &example), example["stdout"], "{name}");
    }
}

#[test]
fn cancelling_matches_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    // WMH-2
    same(&place, &example("task-cancel.running"));
    same(&place, &example("task-cancel.with-children"));
}

/// WMH-5。例の利用者は、親にしようとするTaskの `plan` を持たないので、先に権利で断られる。
/// 任せた後は、例と同じになる
#[test]
fn a_cycle_matches_the_example_once_entrusted() {
    let place = Place::new();
    let mut world = World::new(&place);
    world.tasks();
    let example = example("task-edit.cycle");
    let refused = play(&place, &example);
    assert_eq!(refused["error"]["code"], "not_permitted");
    world.give_plan(2, "T2", 0);
    same(&place, &example);
}

#[test]
fn runs_match_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    // WMH-15。問いは保存できないので、例の二つの相手のうち、先のTaskだけを待つ
    let mut waiting = example("run-start.waiting");
    waiting["stdout"]["error"]["refs"]
        .as_array_mut()
        .unwrap()
        .pop();
    same(&place, &waiting);
    same(&place, &example("run-start.ok"));
    for name in [
        "run-report.failed",
        "run-settle.unknown",
        "run-report.conversation-value",
    ] {
        let place = Place::new();
        World::new(&place).tasks();
        let example = example(name);
        let file = place.dir.join("run/thread-K/ai.jsonl");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let lines = example["ai_file"]["before"]
            .as_array()
            .into_iter()
            .flatten();
        let lines: String = lines.map(|own| format!("{own}\n")).collect();
        fs::write(&file, &lines).unwrap();
        same(&place, &example);
        // 中身を返さないので、書き足さない
        assert_eq!(fs::read_to_string(&file).unwrap(), lines);
    }
}

/// WMH-10。先に、同じ操作IDをほかの操作に使っておく
#[test]
fn a_used_operation_id_matches_the_example() {
    let place = Place::new();
    World::new(&place).tasks();
    let example = example("run-start.op-mismatch");
    let op = example["stdout"]["op"].as_str().unwrap();
    let lead = "wmh:actor/01QAP34GT0EBFWZC64E2P2AQ6Y";
    let args = ["--as", lead, "--op", op, "--title", "題"];
    place.with(&[]).ok("task add", &args, None);
    same(&place, &example);
}

/// 成果物の登録は、まだ扱えない。扱えないと断り、何も変えない
#[test]
fn a_report_with_new_artifacts_is_not_supported_yet() {
    let place = Place::new();
    World::new(&place).tasks();
    let before = fs::read(place.db()).unwrap();
    let got = play(&place, &example("run-report.succeeded"));
    assert_eq!(got["error"]["code"], "unsupported");
    assert_eq!(fs::read(place.db()).unwrap(), before);
}

/// `keys` のほかを、例と比べる
fn same_but(place: &Place, name: &str, keys: &[&str]) {
    let example = example(name);
    let without = |mut reply: Value| {
        for item in reply["data"]["items"].as_array_mut().unwrap() {
            for part in [&["detail"][..], &[]] {
                let own = part.iter().fold(&mut *item, |own, key| &mut own[*key]);
                let own = own.as_object_mut().unwrap();
                own.retain(|key, _| !keys.contains(&key.as_str()));
            }
        }
        even(reply)
    };
    let got = play(place, &example);
    assert_eq!(without(got), without(example["stdout"].clone()), "{name}");
}

#[test]
fn reports_are_shown_as_in_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    same(&place, &example("show.report"));
    same(&place, &example("show.report-interrupted"));
    // 例では、差し戻しと受入の後も、報告の更新番号と日時が、報告した時のまま
    for name in ["show.report-returned", "show.report-for-index"] {
        same_but(&place, name, &["rev", "updated_at"]);
    }
}

/// 定義の文章と、まだ作れない相手（Goal、文書）、Projectのほかを比べる
#[test]
fn tasks_are_shown_as_in_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    let texts = [
        "summary",
        "source",
        "purpose",
        "scope",
        "out_of_scope",
        "conditions",
        "inputs",
        "goals",
        "projects",
    ];
    for name in ["show.task", "show.task-accepted"] {
        same_but(&place, name, &texts);
    }
}

/// 文書のほかの4件。成果物は手で登録したので、作った実行などが違う
#[test]
fn others_are_shown_as_in_the_example() {
    let place = Place::new();
    let mut world = World::new(&place);
    world.project();
    world.tasks();
    let mut example = example("show.others");
    example["argv"].as_array_mut().unwrap().remove(2);
    let mut expected = example["stdout"]["data"]["items"].take();
    expected.as_array_mut().unwrap().remove(0);
    let mut got = play(&place, &example)["data"]["items"].take();
    for own in [&mut got[0], &mut expected[0]] {
        for key in ["summary", "rev"] {
            own[key] = Value::Null;
        }
        for key in ["source", "made_by"] {
            own["detail"][key] = Value::Null;
        }
    }
    assert_eq!(got, expected);
}

/// 問いと文書は保存できないので、ほかの5件を比べる
#[test]
fn resolving_matches_the_example() {
    let place = Place::new();
    World::new(&place).tasks();
    let mut example = example("resolve.ok");
    let argv = example["argv"].as_array_mut().unwrap();
    argv.retain(|own| {
        !["wmh:question", "wmh:doc"]
            .iter()
            .any(|kind| own.as_str().unwrap().starts_with(kind))
    });
    let items = example["stdout"]["data"]["items"].as_array_mut().unwrap();
    items.retain(|own| {
        !["wmh:question", "wmh:doc"]
            .iter()
            .any(|kind| own["ref"].as_str().unwrap().starts_with(kind))
    });
    // 要点は、置いていない
    items[0]["summary"] = Value::Null;
    example["stdout"]["more"]["withheld"] = 0.into();
    same(&place, &example);
}

#[test]
fn errors_match_the_examples() {
    let place = Place::new();
    World::new(&place);
    let mut bytes = fs::read(place.db()).unwrap();
    bytes[60..64].copy_from_slice(&2_u32.to_be_bytes());
    fs::write(place.db(), &bytes).unwrap();
    same(&place, &example("resolve.newer-database"));
    fs::write(place.db(), "架空の、DBではないもの").unwrap();
    same(&place, &example("resolve.unavailable"));
}

/// 例の通し番号は作れないので、位置だけをそろえる
fn position(place: &Place) -> u64 {
    let own = play(place, &example("changes.start"));
    let own = own["data"]["position"].as_str().unwrap();
    let (generation, seq) = own.split_once(':').unwrap();
    assert_eq!(generation, common::world::GENERATION);
    seq.parse().unwrap()
}

#[test]
fn positions_match_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    let now = position(&place).to_string();
    let at = |name: &str, more: &[(&str, &str)]| {
        replaced(
            &example(name),
            &[&[(":412", &*format!(":{now}"))][..], more].concat(),
        )
    };
    same(&place, &at("changes.start", &[]));
    // 待つ秒数だけを、短くする
    same(
        &place,
        &at("changes.wait-timeout", &[(r#""30""#, r#""1""#)]),
    );
    same(&place, &example("changes.resync"));
}

/// 報告した操作の変化を、例の3件と比べる。例の成果物とGoalの分は、ほかの操作で作るか、まだ作れない。
/// 操作IDは選べず、例の発端は、同じ例の実行と報告の発端と食い違うので、比べない
#[test]
fn changes_match_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    let index = place.with(&[("WMH_FOR", "index")]);
    let me = ["--as", "wmh:actor/01QAP386009DMAPE27ZVD7TV32"];
    let from = |seq: u64| format!("{}:{seq}", common::world::GENERATION);
    let all = index.ok(
        "changes",
        &[&me[..], &["--after", &from(0), "--limit", "200"]].concat(),
        None,
    );
    let all = all["data"]["items"].as_array().unwrap();
    let wanted = example("changes.ok")["stdout"]["data"]["items"].take();
    let wanted: Vec<Value> = [0, 1, 3].iter().map(|at| wanted[*at].clone()).collect();
    let part = |own: &Value| json!([own["ref"], own["type"], own["actor"], own["at"]]);
    let first = all
        .iter()
        .position(|own| part(own) == part(&wanted[0]))
        .unwrap();
    let got: Vec<Value> = all[first..first + 3].iter().map(part).collect();
    assert_eq!(got, wanted.iter().map(part).collect::<Vec<_>>());

    // 上限で切った返事の、残りと位置（`changes.more`）
    let after = first as u64;
    let left = all.len() as u64 - after - 2;
    let args = ["--after", &from(after), "--limit", "2"];
    let own = index.ok("changes", &[&me[..], &args].concat(), None);
    let next = from(after + 2);
    assert_eq!(own["data"]["position"], next);
    assert_eq!(
        own["more"],
        json!({"limited": left, "withheld": 0, "next": next})
    );
}

/// 受入を取り消し、その変化を読む（`changes.acceptance`）。発端は、この世界のTaskに付けていない
#[test]
fn a_withdrawn_acceptance_matches_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    let from = format!("{}:{}", common::world::GENERATION, position(&place));
    // 根拠にしているGoalを作れないので、使っている対象の知らせはない
    let mut correct = example("task-correct.ok");
    correct["stdout"]["warnings"] = json!([]);
    same_but_rev(&place, &correct);
    let read = example("changes.acceptance");
    let read = replaced(&read, &[("01QAP30VM0WSGZ9J9NX2JTGCT9:412", &from)]);
    let part = |reply: &Value| {
        let items = reply["data"]["items"].as_array().unwrap().iter();
        let items = items.map(|own| ["ref", "type", "actor"].map(|key| own[key].clone()));
        items.collect::<Vec<_>>()
    };
    let got = play(&place, &read);
    assert_eq!(part(&got), part(&read["stdout"]));
    let shown = play(&place, &example("show.task-accepted"));
    assert_eq!(
        shown["data"]["items"][0]["detail"]["acceptance"],
        Value::Null
    );
}

/// 報告の更新番号のほかを比べる。例では、判断された後も増えていない
fn same_but_rev(place: &Place, example: &Value) {
    let part = |mut reply: Value| {
        for own in reply["data"]["items"].as_array_mut().into_iter().flatten() {
            if own["ref"].as_str().unwrap().starts_with("wmh:report") {
                own["rev"] = Value::Null;
            }
        }
        even(reply)
    };
    let got = play(place, example);
    assert_eq!(
        part(got),
        part(example["stdout"].clone()),
        "{}",
        example["name"]
    );
}

#[test]
fn acceptance_matches_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    // WMH-1、4、8、11、22
    for name in [
        "task-accept.children",
        "task-accept.conflict",
        "task-accept.not-permitted",
        "task-accept.old-version",
    ] {
        same(&place, &example(name));
    }
    // 許可を出せる上のGoalを作れないので、参照は挙がらない
    let mut own = example("task-accept.own-result");
    own["stdout"]["error"]["refs"] = json!([]);
    same(&place, &own);
    for name in ["task-accept.meets-current", "task-accept.ok"] {
        same(&place, &example(name));
    }
    let place = Place::new();
    World::new(&place).tasks();
    same(&place, &example("task-return.ok"));
}

/// 例は、版が決まったことと状態の変化を1件にまとめ、差し戻しをTaskの側に示す。規則は別々に残し、
/// 差し戻しは報告の側に残すので、作ったことと、最後の状態の変化だけを比べる
#[test]
fn history_matches_the_example() {
    let place = Place::new();
    World::new(&place).tasks();
    let example = example("history.ok");
    let got = play(&place, &example);
    let part = |own: &Value| {
        let keys = ["at", "type", "ref", "actor", "from", "to"];
        keys.map(|key| own[key].clone())
    };
    let ends = |own: &Value| {
        let all = own["data"]["events"].as_array().unwrap();
        [part(&all[0]), part(all.last().unwrap())]
    };
    assert_eq!(ends(&got), ends(&example["stdout"]));
    assert_eq!(got["data"]["ref"], example["stdout"]["data"]["ref"]);
}

#[test]
fn refused_visibility_and_grants_match_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    for name in [
        // 人だけができること（WMH-25、26）
        "visibility.agent-loosens",
        "visibility.agent-reaches-links",
        "grant-take-over.by-agent",
        "grant-give.on-behalf-misplaced",
        // WMH-22
        "grant-give.own-results-refused",
    ] {
        same(&place, &example(name));
    }
}

/// 互いに関わらないTaskを変えるもの
#[test]
fn grants_match_the_examples() {
    let place = Place::new();
    World::new(&place).tasks();
    let known = |example: Value| {
        let mut own = example["data"]["grants"].as_array().unwrap().clone();
        own.retain(|own| own["target"] == "wmh:task/01QAP45FG03Y9P0FDN7FXDBJ93");
        own
    };
    // 任せた対象のGoalはまだ作れないので、T1の1件を比べる
    let list = example("grant-list.ok");
    assert_eq!(known(play(&place, &list)), known(list["stdout"].clone()));
    for name in [
        // リードがディレクターに何かを任せると、許可を受けられなくなるので、先に試す（WMH-22）
        "grant-give.own-results-by-director",
        "grant-give.own-results",
        "grant-give.ok",
        "grant-give.answer",
        "grant-revoke.ok",
    ] {
        let example = example(name);
        let mut got = play(&place, &example);
        assert_eq!(got["ok"], true, "{name}: {got}");
        let mut wanted = example["stdout"].clone();
        // 新しい権利のIDは、約束の形だけを確かめてある
        for own in [&mut got, &mut wanted] {
            let own = own["data"].as_object_mut().unwrap();
            assert_eq!(
                own.remove("grant").is_some(),
                name.starts_with("grant-give")
            );
        }
        assert_eq!(got, wanted, "{name}");
    }
    let place = Place::new();
    World::new(&place).tasks();
    same(&place, &example("grant-take-over.ok"));
}

/// 問いは保存できず、作った実行のない成果物には伝わらない。報告と成果物の更新番号は、例と始まりが違う。
/// 残りを、順番も含めて比べる
#[test]
fn visibility_matches_the_examples() {
    for (name, missing) in [
        ("visibility.person-loosens", &[][..]),
        ("visibility.stricter", &["wmh:question", "wmh:artifact"]),
        ("visibility.only-this", &["wmh:artifact"]),
        ("visibility.report", &[]),
        ("visibility.note-failed", &[]),
    ] {
        let place = Place::new();
        let mut world = World::new(&place);
        world.tasks();
        if name == "visibility.only-this" {
            // 例の利用者は、T2の公開範囲を変える権利を持たない。任せてから比べる
            let refused = play(&place, &example(name));
            assert_eq!(refused["error"]["code"], "not_permitted");
            world.give(2, "T2", wmh_rules::rows::Right::Manage, 0);
        }
        let mut example = example(name);
        if ["visibility.report", "visibility.note-failed"].contains(&name) {
            // 作った実行のない成果物を変えられるのは、登録した人だけ
            let [lead, worker] = [2, 3].map(|at| world.actors[at].0.to_string());
            example = replaced(&example, &[(&lead, &worker)]);
        }
        let part = |mut reply: Value| {
            let items = reply["data"]["items"].as_array_mut().unwrap();
            items.retain(|own| {
                let own = own["ref"].as_str().unwrap();
                !missing.iter().any(|kind| own.starts_with(kind))
            });
            for own in items {
                let to = own["ref"].as_str().unwrap();
                if !to.starts_with("wmh:task") || name == "visibility.only-this" {
                    own["rev"] = Value::Null;
                }
            }
            even(reply)
        };
        if name == "visibility.note-failed" {
            // 記録と同じ名前のフォルダがあると、書けない
            let notes = place.db().with_file_name("backups").join("notes.jsonl");
            fs::remove_file(&notes).unwrap();
            fs::create_dir(&notes).unwrap();
        }
        let got = play(&place, &example);
        assert_eq!(got["ok"], true, "{name}: {got}");
        assert_eq!(part(got), part(example["stdout"].clone()), "{name}");
    }
}

/// WMH-41。控えの番号、日時、位置、件数、名前は、作るたびに違う。形、作り手、場所を比べる
#[test]
fn backups_match_the_examples() {
    let place = Place::new();
    let world = World::new(&place);
    fs::create_dir(place.dir.join("外付けの保存場所")).unwrap();
    let part = |reply: &Value| {
        let mut reply = even(reply.clone());
        for own in backups_in(&mut reply) {
            for name in ["id", "at", "position", "objects", "schema"] {
                assert!(own[name] != Value::Null, "{own}");
                own[name] = Value::Null;
            }
            let file = own["place"].as_str().unwrap();
            let (folder, file) = file.rsplit_once('/').unwrap();
            assert!(file.starts_with("wmh-20") && file.ends_with(".sqlite3"));
            own["place"] = folder.into();
            // WMHが足した項目
            own.as_object_mut().unwrap().remove("reapplicable");
        }
        reply
    };
    for name in [
        "backup-create.ok",
        "backup-create.to-by-agent",
        "backup-create.to-by-person",
        "backup-list.ok",
        "backup-verify.ok",
    ] {
        let mut example = example(name);
        if name == "backup-list.ok" {
            // 例では、利用者が先に作っている。ここでは、索引作りが後に作っている
            example["stdout"]["data"]["backups"][0]["by"] = Value::Null;
            example["stdout"]["data"]["backups"][1]["by"] = Value::Null;
        }
        if name == "backup-verify.ok" {
            // 例の世界の時刻で作った、自動の控え
            let listed = place.with(&[]).ok("backup list", &[], None);
            let all = listed["data"]["backups"].as_array().unwrap();
            let auto = all.iter().find(|own| own["by"].is_null()).unwrap();
            let id = "01QAP4QSE0E3RPH4F6A0RQ3TYJ";
            example = replaced(&example, &[(id, auto["id"].as_str().unwrap())]);
        }
        let argv: Vec<&str> = example["argv"].as_array().unwrap()[1..]
            .iter()
            .map(|own| own.as_str().unwrap())
            .collect();
        let input = Some(&example["input"]).filter(|own| !own.is_null());
        let input = input.map(Value::to_string);
        let env = example["env"]["WMH_FOR"].as_str().unwrap();
        let op = example["op"].as_str().unwrap();
        let mut got = place
            .with(&[("WMH_FOR", env)])
            .reply(op, &argv, input.as_deref());
        if name == "backup-list.ok" {
            let maker = format!("wmh:actor/{}", world.actors[4].0);
            let own = &mut got["data"]["backups"];
            let makers: Vec<_> = own
                .as_array()
                .unwrap()
                .iter()
                .map(|own| &own["by"])
                .collect();
            assert_eq!(makers.len(), 2);
            assert!(makers.contains(&&Value::Null) && makers.contains(&&json!(maker)));
            own[0]["by"] = Value::Null;
            own[1]["by"] = Value::Null;
        }
        assert_eq!(part(&got), part(&example["stdout"]), "{name}");
    }
}

/// 返事の中の控えのすべて
fn backups_in(reply: &mut Value) -> Vec<&mut Value> {
    let Some(data) = reply.get_mut("data").and_then(Value::as_object_mut) else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for (name, own) in data {
        match name.as_str() {
            "backup" => all.push(own),
            "backups" => all.extend(own.as_array_mut().unwrap()),
            _ => {}
        }
    }
    all
}

/// WMH-37、41。控えから戻す例の、番号を引き継ぐもの、断るもの。IDと位置、当て直した数、名前は、この世界の
/// ものなので、形だけを比べる
#[test]
fn restores_match_the_examples() {
    let place = Place::new();
    let world = World::new(&place);
    let person = format!("wmh:actor/{}", world.actors[0].0);
    let backup = place.with(&[]).ok("backup list", &[], None);
    let id = backup["data"]["backups"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let play_restore = |name: &str| {
        let mut example = example(name);
        let mut argv: Vec<String> = example["argv"].as_array().unwrap()[1..]
            .iter()
            .map(|own| own.as_str().unwrap().into())
            .collect();
        if let Some(own) = example["input"].get_mut("backup") {
            *own = id.clone().into();
        }
        let at = argv.iter().position(|own| own == "--op").unwrap();
        let op = example["op"].as_str().unwrap().to_owned();
        assert_eq!(argv.remove(at), "--op");
        argv.remove(at);
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        let env = example["env"]["WMH_FOR"].as_str().unwrap();
        let input = example["input"].to_string();
        let mut got = place
            .with(&[("WMH_FOR", env)])
            .reply(&op, &argv, Some(&input));
        for own in [&mut got, &mut example["stdout"]] {
            assert!(own["op"].is_string());
            own["op"] = Value::Null;
        }
        (even(got), even(example["stdout"].clone()))
    };
    let (got, expected) = play_restore("backup-restore.by-agent");
    assert_eq!(got, expected);

    let (got, expected) = play_restore("backup-restore.ok");
    assert_eq!(got["ok"], true, "{got}");
    let (own, wanted) = (&got["data"], &expected["data"]);
    assert_eq!(
        (&own["numbers"], &own["backup"]["id"]),
        (&wanted["numbers"], &json!(id))
    );
    assert_eq!(own["reapplied"], json!({"visibility": 0, "redacted": 0}));
    // `complete` は、WMHが足した項目
    let keys = |own: &Value| {
        let all = own
            .as_object()
            .unwrap()
            .keys()
            .filter(|own| *own != "complete");
        all.cloned().collect::<Vec<_>>()
    };
    assert_eq!((keys(own), &own["complete"]), (keys(wanted), &json!(true)));
    let previous = own["previous_place"].as_str().unwrap();
    assert!(previous.starts_with("backups/wmh-") && previous.ends_with(".sqlite3"));

    // 今のDBにない人を戻すのに、記録がない
    let listed = place.with(&[]).ok("backup list", &[], None);
    let all = listed["data"]["backups"].as_array().unwrap();
    let later = all.iter().find(|own| own["place"] == previous).unwrap();
    let later = later["id"].as_str().unwrap();
    fs::remove_file(place.db().with_file_name("backups").join("notes.jsonl")).unwrap();
    let expected = even(example("backup-restore.cannot-reapply")["stdout"].clone());
    let human = place.with(&[("WMH_FOR", "human")]);
    let args = ["--as", person.as_str(), "--backup", later];
    let got = even(human.call("backup restore", &args, None));
    assert_eq!(
        (&got["ok"], &got["error"]),
        (&json!(false), &expected["error"])
    );
    let args = [&args[..], &["--accept-loss"]].concat();
    let done = human.ok("backup restore", &args, None);
    assert_eq!(
        (&done["data"]["numbers"], &done["data"]["complete"]),
        (&json!("skipped"), &json!(false))
    );

    // 今のDBが読めない
    fs::write(place.db(), "壊れた").unwrap();
    let (got, expected) = play_restore("backup-restore.database-broken");
    assert_eq!(got["ok"], false, "失われた記録につながらない: {got}");
    assert_eq!(
        got["error"]["next"],
        json!(["backup restore --accept-loss"])
    );
    let latest = place.with(&[]).ok("backup list", &[], None);
    let latest = latest["data"]["backups"].as_array().unwrap().iter();
    let latest = latest.filter(|own| own["reapplicable"] == true);
    let latest = latest.max_by_key(|own| own["at"].to_string()).unwrap()["id"]
        .as_str()
        .unwrap();
    let args = ["--as", person.as_str(), "--backup", latest];
    let got = even(human.ok("backup restore", &args, None));
    let (own, wanted) = (&got["data"], &expected["data"]);
    assert_eq!(
        (keys(own), &own["numbers"]),
        (keys(wanted), &wanted["numbers"])
    );
    let previous = own["previous_place"].as_str().unwrap();
    assert!(previous.starts_with("backups/broken-"), "{previous}");
    assert_eq!(own["complete"], true);

    // 控えにいない人には、控えの中の管理者を示す
    fs::write(place.db(), "壊れた").unwrap();
    let nobody = "wmh:actor/01QAP8QZ00YYPN7BZNJT28ZW04";
    let args = ["--as", nobody, "--backup", latest];
    let refused = human.refused("backup restore", &args, None, "not_permitted");
    assert_eq!(
        (&refused["refs"], &refused["rule"]),
        (&json!([person]), &json!("WMH-41"))
    );
}

/// 戻す前の位置は、読み直しになる
#[test]
fn a_position_before_a_restore_is_refused() {
    let place = Place::new();
    World::new(&place);
    let mut example = example("changes.resync");
    let known = place.with(&[]).ok("changes", &[], None);
    let position = known["data"]["position"].as_str().unwrap();
    let old = example["argv"][3].as_str().unwrap().to_owned();
    example = replaced(&example, &[(&old, position)]);
    let argv: Vec<&str> = example["argv"].as_array().unwrap()[1..]
        .iter()
        .map(|own| own.as_str().unwrap())
        .collect();
    let human = place.with(&[("WMH_FOR", "human")]);
    let person = example["argv"][5].as_str().unwrap();
    let listed = human.ok("backup list", &["--as", person], None);
    let id = listed["data"]["backups"][0]["id"].as_str().unwrap();
    human.ok("backup restore", &["--as", person, "--backup", id], None);
    let got = human.reply("changes", &argv, None);
    assert_eq!(even(got), even(example["stdout"].clone()));
}
