//! 約束の例（`contracts/wmh-io/examples/`）を、そのまま呼んで比べる。
//!
//! 文は、空でないことだけを見る。新しく作られるもののIDと、一時フォルダの場所は、比べる前にそろえる。

mod common;

use std::fs::{self, File};

use common::world::World;
use common::{Place, contract};
use serde_json::{Value, json};
use wmh_rules::ids::Ulid;
use wmh_rules::{GrantRevoke, Op};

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
    for key in ["grant", "admin"] {
        if reply["data"][key].is_string() {
            reply["data"][key] = "作られたもの".into();
        }
    }
    reply
}

/// 絞り込んで読むので、`withheld` を `null` にする例（WMH-17）。例では、まだ0になっているものがある。ここに挙げた
/// 例は、0でも `null` でも、返事が `null` であることを確かめる
const NARROWED: [&str; 10] = [
    // --state
    "list.already-limited",
    "list.paged",
    "list.reports-for-index",
    "list.restricted",
    "list.show-restricted",
    // --goal と --depth
    "list.goal-tasks",
    // --to
    "grant-list.ok",
    // --type
    "changes.acceptance",
    "changes.after-restore",
    "changes.visibility",
];

/// 絞り込んだ例なら、あるはずの `withheld` を `null` にする
fn narrowed(mut example: Value) -> Value {
    if NARROWED.contains(&example["name"].as_str().unwrap()) {
        let withheld = &mut example["stdout"]["more"]["withheld"];
        assert!([json!(0), Value::Null].contains(withheld));
        *withheld = Value::Null;
    }
    example
}

/// 対象の属性で絞り込んだ例は、すべて一覧にあり、ほかの例は、件数を示す
#[test]
fn wmh_17_narrowed_examples_are_listed() {
    let filters = [
        (
            "list",
            &["--state", "--project", "--goal", "--assignee", "--depth"][..],
        ),
        ("grant list", &["--to"]),
        ("changes", &["--type"]),
    ];
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/wmh-io/examples"
    );
    let mut found = Vec::new();
    for file in std::fs::read_dir(folder).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        let own = example(name.strip_suffix(".json").unwrap());
        let argv = own["argv"].as_array().unwrap();
        let names = filters.iter().find(|filter| own["op"] == filter.0);
        let has =
            names.is_some_and(|own| argv.iter().any(|arg| own.1.iter().any(|name| arg == name)));
        if has && own["stdout"]["ok"] == true {
            found.push(own["name"].as_str().unwrap().to_owned());
        }
    }
    found.sort();
    let mut listed = NARROWED.map(String::from);
    listed.sort();
    assert_eq!(found, listed);
}

fn same(place: &Place, example: &Value) {
    let mut got = play(place, example);
    let example = narrowed(example.clone());
    // 代わりに記録したことの知らせは、例にあるときだけ比べる。付く条件は usage.rs で確かめる
    let unreviewed = |own: &Value| own["code"] == "proxy_unreviewed";
    let warnings = example["stdout"]["warnings"].as_array();
    if !warnings.is_some_and(|all| all.iter().any(unreviewed))
        && let Some(all) = got["warnings"].as_array_mut()
    {
        all.retain(|own| !unreviewed(own));
    }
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
    World::full(&place);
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

/// 会話の値のファイルと、読む相手（WMH-17、34、40）
#[test]
fn reading_for_ai_matches_the_examples() {
    let place = Place::new();
    World::full(&place);
    let file = place.dir.join("run/thread-K/ai.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let written = |lines: &Value| {
        let lines = lines.as_array().unwrap().iter();
        lines.map(|own| format!("{own}\n")).collect::<String>()
    };
    for name in [
        // WMH-39
        "list.already-limited",
        "list.restricted",
        "list.show-restricted",
        "find.restricted",
        "links.restricted",
        "show.conversation-value",
        "show.conversation-value-failed",
        "show.no-value-file",
        "show.narrower-reader",
        "show.index-keeps-value-file",
        "show.other-reader",
    ] {
        let example = example(name);
        let lines = &example["ai_file"];
        let unwritable = name.ends_with("failed");
        if !lines.is_null() {
            fs::write(&file, written(&lines["before"])).unwrap();
            set_readonly(&file, unwritable);
        }
        same(&place, &example);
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
    world.project();
    let project = common::world::reference("P");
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
    World::full(&place);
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
        World::full(&place);
        same(&place, &example(name));
    }
}

/// `task check` は、文まで例と同じ
#[test]
fn task_check_says_what_the_examples_say() {
    let place = Place::new();
    World::full(&place);
    for name in ["task-check.missing", "task-check.notes"] {
        let example = example(name);
        assert_eq!(play(&place, &example), example["stdout"], "{name}");
    }
}

#[test]
fn cancelling_matches_the_examples() {
    let place = Place::new();
    World::full(&place);
    // WMH-2
    same(&place, &example("task-cancel.running"));
    same(&place, &example("task-cancel.with-children"));
}

/// WMH-5
#[test]
fn a_cycle_matches_the_example() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("task-edit.cycle"));
}

#[test]
fn runs_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    // WMH-15
    same(&place, &example("run-start.waiting"));
    same(&place, &example("run-start.ok"));
    for name in [
        "run-report.failed",
        "run-report.checks",
        "run-report.other-condition",
        "run-settle.unknown",
        "run-report.conversation-value",
    ] {
        let place = Place::new();
        World::full(&place);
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
    World::full(&place);
    let example = example("run-start.op-mismatch");
    let op = example["stdout"]["op"].as_str().unwrap();
    let lead = "wmh:actor/01QAP34GT0EBFWZC64E2P2AQ6Y";
    let args = ["--as", lead, "--op", op, "--title", "題"];
    place.with(&[]).ok("task add", &args, None);
    same(&place, &example);
}

/// 実行と一緒に、新しい成果物も登録する
#[test]
fn a_report_with_a_new_artifact_matches_the_example() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("run-report.succeeded"));
}

/// 引き受けた後に版が変わったTaskへの、直接の報告（WMH-1）
#[test]
fn direct_reports_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("run-report.version-changed"));
    same(&place, &example("run-report.old-version"));
}

#[test]
fn artifacts_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    for name in [
        "artifact-add.ok",
        // WMH-16
        "artifact-integrated.not-accepted",
        "artifact-integrated.ok",
    ] {
        same(&place, &example(name));
    }
    let place = Place::new();
    World::full(&place);
    same(&place, &example("artifact-version.ok"));
}

/// 秘密の例の本文は、鍵の代わりの文なので、鍵の形の文字に替えて呼ぶ（WMH-28）
#[test]
fn documents_match_the_examples() {
    for name in ["doc-revise.ok", "doc-revise.title"] {
        let place = Place::new();
        World::full(&place);
        same(&place, &example(name));
    }
    let place = Place::new();
    World::full(&place);
    same(&place, &example("doc-add.ok"));
    same(&place, &example("show.doc-replaced"));
    let mut secret = example("doc-add.secret");
    secret["input"]["body"] = format!("つなぎ方\nsk-{}", "a1B2".repeat(12)).into();
    assert_eq!(play(&place, &secret), secret["stdout"]);
}

#[test]
fn links_match_the_examples() {
    for name in ["link-add.ok", "link-remove.ok"] {
        let place = Place::new();
        World::full(&place);
        same(&place, &example(name));
    }
}

/// WMH-25
#[test]
fn reviews_match_the_examples() {
    for name in ["review.by-proxy", "review.confirm", "review.cancel"] {
        let place = Place::new();
        World::full(&place);
        same(&place, &example(name));
    }
}

#[test]
fn lists_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    for name in [
        "list.paged",
        "list.goal-tasks",
        "list.reports-for-index",
        "list.unsupported",
    ] {
        same(&place, &example(name));
    }
}

#[test]
fn searches_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    for name in [
        "find.ok",
        "find.decision",
        "find.none",
        "diff.doc",
        "links.ok",
        "links.unclear",
    ] {
        same(&place, &example(name));
    }
    same(&place, &example("links.range"));
    same(&place, &example("diff.task"));
}

#[test]
fn a_thread_is_looked_up_like_the_example() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("links.thread"));
}

#[test]
fn work_at_hand_matches_the_examples() {
    let place = Place::new();
    World::full(&place);
    for name in [
        "next.worker",
        "next.lead",
        "brief.task",
        "brief.task-answer-hidden",
        "brief.goal",
        "brief.task-inputs",
    ] {
        same(&place, &example(name));
    }
}

/// 番の並びは、約束では決まっていない。種類と参照の順に並べ直して比べる
#[test]
fn turns_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    for name in ["inbox.person", "inbox.agent"] {
        let example = example(name);
        let sorted = |mut reply: Value| {
            let items = reply["data"]["items"].as_array_mut().unwrap();
            items.sort_by_key(|own| (own["kind"].to_string(), own["ref"].to_string()));
            reply
        };
        let got = play(&place, &example);
        assert_eq!(sorted(got), sorted(example["stdout"].clone()), "{name}");
    }
}

#[test]
fn reports_are_shown_as_in_the_examples() {
    let place = Place::new();
    World::full(&place);
    for name in [
        "show.report",
        "show.report-interrupted",
        "show.report-returned",
        "show.report-for-index",
        "show.report-title-for-index",
    ] {
        same(&place, &example(name));
    }
}

#[test]
fn tasks_are_shown_as_in_the_examples() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("show.task"));
    same(&place, &example("show.task-accepted"));
}

#[test]
fn others_are_shown_as_in_the_example() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("show.others"));
}

#[test]
fn resolving_matches_the_example() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("resolve.ok"));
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
    World::full(&place);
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

/// 例の5件は、二つの操作の変化。操作IDで選んで比べる。`source` は対象の発端で、報告と一緒に
/// 登録した成果物では、報告のもの
#[test]
fn changes_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    let human = place.with(&[("WMH_FOR", "human")]);
    let person = common::world::reference("U");
    let from = |seq: u64| format!("{}:{seq}", common::world::GENERATION);
    let read = |after: &str, more: &[&str]| {
        let args = ["--as", &person, "--after", after];
        human.ok("changes", &[&args[..], more].concat(), None)
    };
    let (mut all, mut after) = (Vec::new(), from(0));
    loop {
        let page = read(&after, &["--limit", "200"]);
        all.extend(page["data"]["items"].as_array().unwrap().clone());
        after = page["data"]["position"].as_str().unwrap().into();
        if page["more"]["limited"] == 0 {
            break;
        }
    }
    let wanted = example("changes.ok")["stdout"]["data"]["items"].take();
    let wanted = wanted.as_array().unwrap();
    let ops: Vec<&Value> = wanted.iter().map(|own| &own["op"]).collect();
    let got: Vec<&Value> = all.iter().filter(|own| ops.contains(&&own["op"])).collect();
    assert_eq!(got, wanted.iter().collect::<Vec<_>>());

    // 上限で切った返事。残りの件数だけが、この世界のもの
    let at = all.iter().position(|own| *own == wanted[0]).unwrap() as u64;
    let more = example("changes.more");
    let positions = [(":407", format!(":{at}")), (":409", format!(":{}", at + 2))];
    let positions = positions.each_ref().map(|(from, to)| (*from, to.as_str()));
    let mut more = replaced(&more, &positions);
    more["stdout"]["more"]["limited"] = (all.len() as u64 - at - 2).into();
    same(&place, &more);
}

/// 参照から、版を除く
fn plain_ref(own: &str) -> String {
    own.split('@').next().unwrap().into()
}

/// 公開範囲を変え、本文を消した後の変化を、索引のために読む。例の操作IDで行う。時刻と、位置は選べない
#[test]
fn a_closed_object_is_told_like_the_example() {
    let place = Place::new();
    World::full(&place);
    let wanted = narrowed(example("changes.visibility"));
    let items = wanted["stdout"]["data"]["items"].as_array().unwrap();
    let text = |at: usize, key: &str| items[at][key].as_str().unwrap();
    let human = place.with(&[("WMH_FOR", "human")]);
    let person = common::world::reference("U");
    let shut = json!({"ai": {"all": "deny"}, "linked": false}).to_string();
    // どちらもリードのものなので、管理者として、先に権利を引き取る。報告の権利は、Taskの権利で決まる
    for on in [plain_ref(text(0, "ref")), common::world::reference("T2")] {
        human.ok("grant take-over", &[&on, "--as", &person], None);
    }
    let start = position(&place);
    let args = [
        text(0, "ref"),
        text(1, "ref"),
        "--as",
        &person,
        "--op",
        text(0, "op"),
    ];
    human.ok("visibility", &args, Some(&shut));
    let last = items.len() - 1;
    let args = ["--target", text(last, "ref"), "--reason", "誤って書いた"];
    let args = [&args[..], &["--as", &person, "--op", text(last, "op")]].concat();
    human.ok("redact", &args, None);
    let from = format!(":{start}");
    let mut got = play(&place, &replaced(&wanted, &[(":412", &from)]));
    let mut wanted = wanted["stdout"].clone();
    for own in [&mut got, &mut wanted] {
        own["data"]["position"] = Value::Null;
        let items = own["data"]["items"].as_array_mut().unwrap();
        items.iter_mut().for_each(|own| own["at"] = Value::Null);
    }
    assert_eq!(got, wanted);
}

/// どこにも送れなくした問いに答えが出たことを、索引のために読む（WMH-17）。時刻と位置は選べない。
///
/// 例の問いは、例の世界では確定済みなので、読み始める位置の前に再開する。このため、参照には版が付く。答えと確定は
/// 別の操作なので、確定の操作IDは例と違う
#[test]
fn a_judgment_on_a_closed_question_is_told_like_the_example() {
    let place = Place::new();
    World::full(&place);
    let wanted = example("changes.denied-for-index");
    let items = wanted["stdout"]["data"]["items"].as_array().unwrap();
    let text = |at: usize, key: &str| items[at][key].as_str().unwrap();
    let human = place.with(&[("WMH_FOR", "human")]);
    let person = common::world::reference("U");
    let question = text(0, "ref").split('@').next().unwrap();
    // 今の更新番号を指定して、問いを変える
    let judge = |op: &str, more: &[&str], input: Option<&str>| {
        let own = human.ok("show", &[question, "--as", &person], None);
        let rev = own["data"]["items"][0]["rev"].to_string();
        let args = [question, "--as", &person, "--expect", &rev];
        human.ok(op, &[&args[..], more].concat(), input);
    };
    let start = position(&place);
    let shut = json!({"ai": {"all": "deny"}, "linked": false}).to_string();
    let args = [question, "--as", &person, "--op", text(0, "op")];
    human.ok("visibility", &args, Some(&shut));
    let task = common::world::reference("T2");
    let args = [
        question, "--as", &person, "--to", &task, "--role", "related",
    ];
    human.ok("link add", &args, None);
    let answer = ["--kind", "answer", "--text", "消してよい"];
    let answer = [&answer[..], &["--op", text(1, "op")]].concat();
    judge("question answer", &answer, None);
    let op = ["--op", text(2, "op")];
    judge("question conclude", &op, Some(r#"{"text": "消してよい"}"#));

    let from = format!(":{start}");
    let mut got = play(&place, &replaced(&wanted, &[(":416", &from)]));
    let mut wanted = wanted["stdout"].clone();
    for own in [&mut got, &mut wanted] {
        own["data"]["position"] = Value::Null;
        let items = own["data"]["items"].as_array_mut().unwrap();
        items.iter_mut().for_each(|own| own["at"] = Value::Null);
    }
    assert_eq!(got, wanted);
}

/// 控えの後に作って、消した文書と厳しくした文書は、戻すと失われ、参照だけが出る（WMH-17、37）。文書の参照、位置、
/// 時刻は選べない。消した件の時刻は、戻した時ではなく、消した時。
///
/// 例の世界では、60分に人が報告 R8 の公開範囲を緩めている。初めから読むと、この1件も返るが、例にはない
#[test]
fn a_change_of_a_lost_object_after_a_restore_matches_the_example() {
    let place = Place::new();
    World::full(&place);
    let wanted = example("changes.after-restore");
    let items = wanted["stdout"]["data"]["items"].as_array().unwrap();
    let text = |at: usize, key: &str| items[at][key].as_str().unwrap();
    let human = place.with(&[("WMH_FOR", "human")]);
    let person = common::world::reference("U");
    let by = ["--as", person.as_str()];
    let made = human.ok("backup create", &by, None);
    let backup = made["data"]["backup"]["id"].as_str().unwrap();
    let doc = json!({"title": "控えの後の文書", "body": "控えの後の本文"});
    let [erased, closed] = [(); 2].map(|()| human.make("doc add", &by, doc.clone()));
    let target = format!("{erased}@1");
    let args = ["--target", &target, "--reason", "誤って書いた"];
    let args = [&args[..], &by[..], &["--op", text(0, "op")]].concat();
    human.ok("redact", &args, None);
    let shut = json!({"ai": {"all": "deny"}, "linked": false}).to_string();
    let args = [&[closed.as_str()], &by[..]].concat();
    human.ok("visibility", &args, Some(&shut));
    let start = format!("{}:0", common::world::GENERATION);
    let args = [&by[..], &["--type", "redacted", "--after", &start]].concat();
    let told = human.ok("changes", &args, None);
    let erased_at = told["data"]["items"].as_array().unwrap().last().unwrap()["at"].clone();

    // 戻した件の操作IDは、戻す操作のもの
    let args = [&by[..], &["--backup", backup, "--op", text(1, "op")]].concat();
    human.ok("backup restore", &args, None);
    let now = human.ok("changes", &by, None);
    let now = now["data"]["position"].as_str().unwrap();
    let generation = now.split_once(':').unwrap().0;

    // 例の世代と、例の文書の参照を、ここでのものに替える
    let old = wanted["stdout"]["data"]["position"].as_str().unwrap();
    let old = old.split_once(':').unwrap().0;
    let docs = [0, 1].map(|at| text(at, "ref").split('@').next().unwrap());
    let pairs = [(old, generation), (docs[0], &erased), (docs[1], &closed)];
    let wanted = replaced(&wanted, &pairs);
    let mut got = play(&place, &wanted);
    let loosened = got["data"]["items"].as_array_mut().unwrap().remove(0);
    let report = common::world::reference("R8");
    assert_eq!(
        (&loosened["ref"], &loosened["type"]),
        (&json!(report), &json!("visibility"))
    );
    assert_eq!(got["data"]["items"][0]["at"], erased_at);
    let mut wanted = narrowed(wanted)["stdout"].clone();
    for own in [&mut got, &mut wanted] {
        own["data"]["position"] = Value::Null;
        let items = own["data"]["items"].as_array_mut().unwrap();
        items.iter_mut().for_each(|own| own["at"] = Value::Null);
    }
    assert_eq!(got, wanted);
}

/// 控えの後にできた版は、戻すと失われる。その後の版は、番号を飛ばさずに続く（WMH-36）
#[test]
fn a_version_lost_by_a_restore_matches_the_example() {
    let place = Place::new();
    World::full(&place);
    let wanted = example("resolve.lost-version");
    let doc = wanted["argv"][2]
        .as_str()
        .unwrap()
        .split('@')
        .next()
        .unwrap();
    let human = place.with(&[("WMH_FOR", "human")]);
    let person = common::world::reference("U");
    let me = ["--as", person.as_str()];
    let made = human.ok("backup create", &me, None);
    let revise = |body: &str| {
        let own = human.ok("show", &[&[doc][..], &me].concat(), None);
        let own = &own["data"]["items"][0];
        let (rev, owner) = (own["rev"].to_string(), own["detail"]["owner"].as_str());
        let args = [
            doc,
            "--expect",
            &rev,
            "--body",
            body,
            "--as",
            owner.unwrap(),
        ];
        let agent = place.with(&[("WMH_FOR", "ai:claude")]);
        agent.ok("doc revise", &args, None)["data"]["items"][0]["version"].clone()
    };
    let lost = revise("控えの後の本文");
    let id = made["data"]["backup"]["id"].as_str().unwrap();
    human.ok(
        "backup restore",
        &[&me[..], &["--backup", id]].concat(),
        None,
    );
    let now = revise("戻した後の本文");
    // 例の版の番号に、この世界の番号を当てる
    let numbers = [("@3", format!("@{lost}")), ("@4", format!("@{now}"))];
    let numbers = numbers.each_ref().map(|(from, to)| (*from, to.as_str()));
    let mut wanted = replaced(&wanted, &numbers);
    let mut got = play(&place, &wanted);
    let numbers = [lost, now.clone()];
    for (own, number) in wanted["stdout"]["data"]["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(numbers)
    {
        (own["version"], own["current_version"]) = (number, now.clone());
    }
    for own in [&mut got, &mut wanted["stdout"]] {
        for own in own["data"]["items"].as_array_mut().unwrap() {
            (own["rev"], own["updated_at"]) = (Value::Null, Value::Null);
        }
    }
    assert_eq!(got, wanted["stdout"]);
}

/// 保存した値が、決まった形でない
#[test]
fn an_internal_error_matches_the_example() {
    let place = Place::new();
    World::full(&place);
    let conn = rusqlite::Connection::open(place.db()).unwrap();
    conn.execute_batch("UPDATE tasks SET ai = '{'").unwrap();
    drop(conn);
    same(&place, &example("resolve.internal"));
}

/// 受入を取り消し、その変化を読む（`changes.acceptance`）。取り消した操作のIDと時刻は選べない
#[test]
fn a_withdrawn_acceptance_matches_the_examples() {
    let place = Place::new();
    World::full(&place);
    let from = format!("{}:{}", common::world::GENERATION, position(&place));
    same(&place, &example("task-correct.ok"));
    let read = narrowed(example("changes.acceptance"));
    let read = replaced(&read, &[("01QAP30VM0WSGZ9J9NX2JTGCT9:412", &from)]);
    let part = |reply: &Value| {
        let items = reply["data"]["items"].as_array().unwrap().iter();
        let keys = ["ref", "type", "actor", "source"];
        let items = items.map(|own| keys.map(|key| own[key].clone()));
        items.collect::<Vec<_>>()
    };
    let got = play(&place, &read);
    assert_eq!(part(&got), part(&read["stdout"]));
    assert_eq!(got["more"], read["stdout"]["more"]);
    let shown = play(&place, &example("show.task-accepted"));
    assert_eq!(
        shown["data"]["items"][0]["detail"]["acceptance"],
        Value::Null
    );
}

#[test]
fn acceptance_matches_the_examples() {
    let place = Place::new();
    World::full(&place);
    // WMH-1、4、8、11、22
    for name in [
        "task-accept.children",
        "task-accept.conflict",
        "task-accept.not-permitted",
        "task-accept.old-version",
        "task-accept.own-result",
    ] {
        same(&place, &example(name));
    }
    for name in ["task-accept.meets-current", "task-accept.ok"] {
        same(&place, &example(name));
    }
    let place = Place::new();
    World::full(&place);
    same(&place, &example("task-return.ok"));
    // 差し戻された後の、担当の番
    same(&place, &example("next.returned"));
}

/// 例の履歴には、題と権利の直しが載っていないので、ほかの種類だけを比べる
#[test]
fn history_matches_the_examples() {
    let place = Place::new();
    World::full(&place);
    for name in ["history.ok", "history.report-returned"] {
        let example = example(name);
        let mut got = play(&place, &example);
        let events = got["data"]["events"].as_array_mut().unwrap();
        events.retain(|own| !["edited", "rights"].contains(&own["type"].as_str().unwrap()));
        assert_eq!(got, example["stdout"], "{name}");
    }
}

/// 任せて取り消した権利の件は、すべての項目を比べる。取り消しは、例の時刻と操作IDで行う
#[test]
fn history_of_rights_matches_the_example() {
    let place = Place::new();
    let mut world = World::full(&place);
    let example = example("history.rights");
    let given = &example["stdout"]["data"]["events"][0]["grant"]["id"];
    let revoke = GrantRevoke {
        grant: Ulid::parse(given.as_str().unwrap()).unwrap(),
        expect: None,
        reason: Some("担当を替える".into()),
    };
    world.step_named(0, 100, "hg2", Op::GrantRevoke(revoke));

    let mut got = play(&place, &example);
    let events = got["data"]["events"].as_array_mut().unwrap();
    events.retain(|own| own["type"] == "rights");
    assert_eq!(got, example["stdout"]);
}

#[test]
fn refused_visibility_and_grants_match_the_examples() {
    let place = Place::new();
    World::full(&place);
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

#[test]
fn grants_match_the_examples() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("grant-list.ok"));
    for name in [
        // 互いに関わらないTaskを変えるもの。リードがディレクターに何かを任せると、許可を受けられなくなるので、
        // 先に試す（WMH-22）
        "grant-give.own-results-by-director",
        "grant-give.own-results",
        "grant-give.ok",
        "grant-give.answer",
        "grant-revoke.ok",
    ] {
        same(&place, &example(name));
    }
    let place = Place::new();
    World::full(&place);
    same(&place, &example("grant-take-over.ok"));
}

/// 一緒に変わったものの順は、約束では、元になった対象が先と決まるだけなので、2件目からは並べ直して比べる
#[test]
fn visibility_matches_the_examples() {
    for name in [
        "visibility.person-loosens",
        "visibility.stricter",
        "visibility.only-this",
        "visibility.report",
        "visibility.note-failed",
    ] {
        let place = Place::new();
        World::full(&place);
        let example = example(name);
        if name == "visibility.note-failed" {
            // 写した世界では場所が変わったので、先に一つ変えて、番号の上限を書かせておく
            same(&place, &self::example("task-ready.ok"));
            // 記録と同じ名前のフォルダがあると、書けない
            let notes = place.db().with_file_name("backups").join("notes.jsonl");
            fs::remove_file(&notes).unwrap();
            fs::create_dir(&notes).unwrap();
        }
        let sorted = |mut reply: Value| {
            if let Some(items) = reply["data"]["items"].as_array_mut() {
                items[1..].sort_by_key(|own| own["ref"].to_string());
            }
            even(reply)
        };
        let got = play(&place, &example);
        assert_eq!(sorted(got), sorted(example["stdout"].clone()), "{name}");
    }
}

/// 例の目標を変えるもの。互いに関わる例は、状態を作り直す
#[test]
fn goals_match_the_examples() {
    for names in [
        &[
            "goal-add.ok",
            "goal-achieve.automation",
            "goal-achieve.unmet",
        ][..],
        &[
            "goal-abandon.ok",
            "goal-reopen.ok",
            "goal-achieve.ok",
            "goal-assess.by-child",
        ],
        &["goal-start.ok", "goal-assess.ok", "goal-assess.unmet"],
        &["goal-edit.ok"],
        // WMH-5、6
        &["goal-require.ok"],
    ] {
        let place = Place::new();
        World::full(&place);
        for name in names {
            same(&place, &example(name));
        }
    }
}

/// 例の問いを変えるもの。どれも同じ問いを初めの番号から変えるので、互いに関わらないものだけを続ける
#[test]
fn questions_match_the_examples() {
    let refused = [
        // WMH-1、21、25
        "question-conclude.asker",
        "question-conclude.person-only",
        "question-conclude.target-changed",
    ];
    let asked = [
        "question-ask.ok",
        "question-ask.group",
        "question-ask.decided",
    ];
    let one = |name| vec![name];
    let mut all = vec![[&refused[..], &asked, &["question-reopen.ok"]].concat()];
    all.extend(
        [
            "question-answer.counter",
            "question-conclude.first",
            "question-conclude.many",
            "question-conclude.ok",
            "question-defer.ok",
            "question-edit.ok",
            "question-withdraw.ok",
        ]
        .map(one),
    );
    for names in all {
        let place = Place::new();
        World::full(&place);
        for name in names {
            same(&place, &example(name));
        }
    }
}

#[test]
fn questions_are_shown_as_in_the_examples() {
    let place = Place::new();
    World::full(&place);
    for name in [
        "show.question",
        "show.question-resolved",
        // WMH-17、33
        "show.question-conclusion-hidden",
        "show.question-version",
    ] {
        same(&place, &example(name));
    }
}

/// 達成できない条件の挙げ方は、文も例と同じ
#[test]
fn goals_are_shown_as_in_the_examples() {
    let place = Place::new();
    World::full(&place);
    same(&place, &example("show.goal"));
    same(&place, &example("show.goal-achieved"));
    // WMH-25
    same(&place, &example("show.goal-assessed-by-proxy"));
    let example = example("goal-achieve.unmet");
    let got = play(&place, &example);
    let missing = |own: &Value| own["error"]["missing"].clone();
    assert_eq!(missing(&got), missing(&example["stdout"]));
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

    let tried = |name: &str, answer: (Value, Value)| {
        let (mut got, mut expected) = answer;
        for own in [&mut got, &mut expected] {
            own["op"] = Value::Null;
            for part in ["backup", "reapplied"] {
                assert!(own["data"][part].take().is_object(), "{name}");
            }
        }
        assert_eq!(got, expected, "{name}");
    };
    let name = "backup-restore.tried";
    tried(name, play_restore(name));

    let (got, expected) = play_restore("backup-restore.ok");
    assert_eq!(got["ok"], true, "{got}");
    let (own, wanted) = (&got["data"], &expected["data"]);
    assert_eq!(
        (&own["numbers"], &own["backup"]["id"]),
        (&wanted["numbers"], &json!(id))
    );
    assert_eq!(own["reapplied"], json!({"visibility": 0, "redacted": 0}));
    let keys = |own: &Value| own.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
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
    let dry = [&args[..], &["--dry-run"]].concat();
    let name = "backup-restore.tried-broken";
    let wanted = even(example(name)["stdout"].clone());
    tried(name, (even(human.ok("backup restore", &dry, None)), wanted));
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
