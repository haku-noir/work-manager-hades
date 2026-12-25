//! 使い方に出す、項目と指定の説明。選べる値と、JSONの形も、ここに書く。

/// どの操作でも同じ説明。項目の名前は、`_` でつなぐ
const COMMON: &[(&str, &str)] = &[
    (
        "json",
        "返事を、約束の形のJSONで出す。人向けの文で省いた項目も、すべて入る",
    ),
    ("space", "データの領域。扱えるのは main だけ"),
    ("data", "データの根元。絶対パス"),
    ("as", "操作する人。wmh:actor/<ID>"),
    ("for", "読む相手。human、index、ai、ai:<プロバイダ>"),
    (
        "decided-by",
        "代わりに記録するときの、判断した人。--source も要る",
    ),
    ("channel", "経路。cli か screen"),
    ("source", "発端の参照。@<ファイル> なら、ファイルから読む"),
    ("op", "操作ID（ULID）。同じIDで送り直すと、一度だけ反映する"),
    ("input", "項目をJSONで渡すファイル。- なら標準入力"),
    ("expect", "読んだときの更新番号（rev）。違っていれば断る"),
    ("dry-run", "何が変わるかを示し、保存しない"),
    (
        "secret-checked",
        "秘密らしい文字列を、秘密ではないと確かめた",
    ),
    ("help", "この使い方"),
    ("limit", "返す件数。200まで"),
    ("after", "続きを読む位置。前の返事の next"),
    ("wait", "変化があるまで待つ秒数。3600まで"),
    ("show_restricted", "制限のあるものも、題を出す"),
    (
        "depth",
        "direct、children（内訳も）、subgoals（子の目標のものも）",
    ),
    ("all", "置き換え済みと却下の文書、差し戻された報告も探す"),
    ("same_version", "同じ版へ結んだものだけにする"),
    (
        "match",
        "消す文字列。値は - だけで、文字列は標準入力から渡す",
    ),
    ("count", "一覧で見た件数。短い文字列を消すときに要る"),
    ("target", "本文の全体を消す、報告か、文書か成果物の版"),
    // 文章
    ("title", "題。1行で120文字まで"),
    ("summary", "要点。1行で240文字まで"),
    ("name", "名前。1行で120文字まで"),
    ("admin_name", "最初の管理者の名前。1行で120文字まで"),
    ("purpose", "目的。依頼するときに要る"),
    ("outcome", "目指す状態"),
    ("scope", "範囲"),
    ("out_of_scope", "対象外"),
    ("body", "本文"),
    ("note", "注記"),
    ("reason", "理由"),
    ("checked", "確かめたこと"),
    ("unchecked", "確かめていないこと"),
    ("integrate_into", "取り込み先の予定"),
    ("into", "取り込み先。依頼で決めた予定と同じ文にする"),
    ("group_title", "questions に並べた問いの、組の題"),
    ("recommended_reason", "推奨する理由"),
    ("condition", "再検討の条件"),
    // 相手
    ("to", "相手"),
    ("assignee", "担当。wmh:actor/<ID>"),
    ("requester", "依頼者。wmh:actor/<ID>"),
    ("executor", "実行した人。代わりに記録するとき"),
    (
        "on_behalf_of",
        "誰宛ての問いか。wmh:actor/<ID>。right が answer のときだけ",
    ),
    ("project", "wmh:project/<ID>"),
    ("goal", "wmh:goal/<ID>"),
    ("report", "受け入れる報告。show の report_in_review にある"),
    ("corrects", "訂正する報告。wmh:report/<ID>"),
    ("replaced_by", "後の文書。wmh:doc/<ID>"),
    ("child", "必要な子の目標。wmh:goal/<ID>"),
    ("criterion", "条件のID。show の criteria にある"),
    ("grant", "権利の番号。grant list の id"),
    ("clear", "外す理由のID。show の waits にある"),
    ("backup", "控えの番号。backup list の id"),
    ("place", "場所。パスか、参照"),
    ("digest", "照合値"),
    // 番号と真偽
    ("choice", "選択肢の番号。1から"),
    ("recommended", "推奨する選択肢の番号。1から"),
    ("admin", "管理者にするか"),
    ("ready", "起票と一緒に、依頼できる状態にする"),
    ("start", "起票と一緒に、引き受けて実行を始める"),
    ("remove", "外す"),
    (
        "blocks",
        "yes なら、解けるまで run start を断る。no なら、待っていると示すだけ。もう動いている実行は、\
         どちらでも止まらず、報告もできる",
    ),
    ("linked", "結んだ記録にも当てはめる"),
    ("may_delegate", "さらに任せてよい"),
    ("person_only", "宛先の本人だけが答えられる"),
    ("meets_current", "古い版での報告が、今の条件も満たす"),
    ("for_old_target", "対象の古い版への答え"),
    ("end_runs", "動いている実行を、不明にして終わらせる"),
    ("detach", "親から外す"),
    ("accept_loss", "当て直せないものがあっても戻す"),
    // 選べる値
    ("external", "外に出してよいか。none、limited、public"),
    ("availability", "available、unverified、lost"),
    // JSONの形
    ("ai", r#"{"all": "allow", "except": {"codex": "deny"}}"#),
    ("derived_from", r#"["wmh:doc/<ID>"]"#),
    ("projects", r#"["wmh:project/<ID>"]"#),
    ("goals", r#"["wmh:goal/<ID>"]"#),
    ("conditions", r#"["<受入条件>"]"#),
    ("criteria", r#"[{"text": "<達成条件>"}]"#),
    ("inputs", r#"["wmh:doc/<ID>@<版>"]"#),
    ("evidence", r#"["wmh:report/<ID>"]"#),
    ("options", r#"[{"label": "<選択肢>", "text": "<説明>"}]"#),
    ("targets", r#"["wmh:doc/<ID>@<版>"]"#),
    ("links", r#"["wmh:goal/<ID>", "wmh:task/<ID>"]"#),
    ("conclusion", r#"{"choice": 1, "text": "<答え>"}"#),
    (
        "questions",
        r#"[{"kind": "decide", "to": "wmh:actor/<ID>", "title": "<題>", "text": "<問い>"}]"#,
    ),
    ("keep", r#"["wmh:task/<ID>"]"#),
    ("made_from", r#"["wmh:artifact/<ID>@<版>"]"#),
];

/// 成果物の場所の書き方。絶対パスは、ほかのPCで開けず、人の名前が入ることもあるので、勧めない
const PLACE: &str = "場所。コミットなら git:<リポジトリID>@<コミット>、その中のファイルなら \
                     git:<リポジトリID>@<コミット>:<パス>、ほかのファイルなら file:<相対パス>。\
                     リポジトリIDは、最初のコミットの番号。枝は動くので、その先頭のコミットを書く";
const ARTIFACTS: &str = r#"[{"title": "<題>", "kind": "code", "place": "git:<リポジトリID>@<コミット>"}]。kind は自由に書く（code、document、data など）。place は、ファイルなら git:<リポジトリID>@<コミット>:<パス> か file:<相対パス>。リポジトリIDは最初のコミットの番号。枝は動くので、その先頭のコミットを書く"#;

/// 操作ごとに違う説明。[`COMMON`] より先に見る
const EACH: &[(&str, &str, &str)] = &[
    (
        "task add",
        "requester",
        "依頼者。wmh:actor/<ID>。依頼するとき（--ready、--start）に要る。人が省くと、自分になる。エージェントは\
         推し量らないので、必ず渡す。自分が依頼するなら、自分のID",
    ),
    (
        "task add",
        "conditions",
        r#"["<受入条件>"]。依頼するときに要る"#,
    ),
    (
        "run report",
        "body",
        "本文。変えたこと、決めたこと、そのわけ",
    ),
    (
        "run report",
        "checks",
        r#"[{"condition": "<ID>", "result": "met", "how": "<どう確かめたか>"}]。受入条件ごとの確かめ。condition は、作業の brief か show の conditions にある id。result は met、unmet、unknown。how は省ける。書かない条件があってもよい"#,
    ),
    ("run report", "artifacts", ARTIFACTS),
    ("artifact add", "place", PLACE),
    ("artifact version", "place", PLACE),
    ("actor add", "kind", "person、agent、automation"),
    ("actor edit", "state", "active、retired"),
    ("project add", "parent", "親。wmh:project/<ID>"),
    ("project edit", "parent", "親。wmh:project/<ID>"),
    ("project edit", "state", "active、retired"),
    (
        "goal assess",
        "result",
        "met（満たした。evidence も要る）、unmet、unknown",
    ),
    ("question ask", "kind", "decide（決める）、fact（確かめる）"),
    ("question ask", "text", "問いの文"),
    (
        "question ask",
        "to",
        "宛先。wmh:actor/<ID>。決める問いには要る",
    ),
    ("question edit", "text", "問いの文"),
    ("question answer", "kind", "answer、counter（質問を返す）"),
    ("question answer", "text", "答えか、質問の文"),
    (
        "question conclude",
        "choice",
        "選択肢の番号。1から。text か、どちらかは要る",
    ),
    (
        "question conclude",
        "text",
        "答えの文。choice か、どちらかは要る",
    ),
    (
        "question conclude",
        "items",
        r#"[{"question": "wmh:question/<ID>", "expect": 1, "choice": 1}]"#,
    ),
    ("task add", "parent", "親。wmh:task/<ID>"),
    ("task edit", "parent", "親。wmh:task/<ID>"),
    (
        "task wait",
        "kind",
        "question（問いの答え）、external（外部の都合）",
    ),
    ("task wait", "on", "待つ問い。wmh:question/<ID>"),
    ("task wait", "text", "外部の都合の説明"),
    (
        "task depend",
        "kind",
        "done（完了を待つ）、integrated（取り込みを待つ）",
    ),
    ("task depend", "on", "先のTask。wmh:task/<ID>"),
    ("run report", "result", "succeeded、failed、interrupted"),
    ("run settle", "to", "unknown、failed、interrupted"),
    (
        "artifact add",
        "kind",
        "種類。自由に書く。例：code、document、data、video",
    ),
    (
        "artifact integrated",
        "as",
        r#""git:<リポジトリ>@<コミット>:<パス>""#,
    ),
    ("doc add", "state", "draft、current"),
    ("doc revise", "state", "draft、current、replaced、rejected"),
    (
        "grant give",
        "right",
        "manage、plan、accept、achieve、answer、own-results",
    ),
    ("grant give", "to", "任せる相手。wmh:actor/<ID>"),
    ("grant list", "to", "任された人。wmh:actor/<ID>"),
    ("link add", "to", "結ぶ相手の参照"),
    ("link add", "role", "reflected_in（反映した場所）、related"),
    ("link remove", "to", "結んだ相手の参照"),
    ("link remove", "role", "reflected_in、related"),
    (
        "review",
        "items",
        r#"[{"record": "<ID>", "action": "confirm"}]。action は confirm、cancel。cancel には reason も。record は inbox にある"#,
    ),
    (
        "backup create",
        "to",
        "控えを書くフォルダ。省くと、いつもの場所",
    ),
    (
        "backup restore",
        "backup",
        "控えの番号。backup list の id。place か、どちらかは要る",
    ),
    ("backup restore", "place", "ほかの場所の控えのファイル"),
    (
        "visibility",
        "ai",
        r#"{"all": "allow", "except": {"codex": "deny"}}。external か、どちらかは要る"#,
    ),
    (
        "visibility",
        "external",
        "外に出してよいか。none、limited、public。ai か、どちらかは要る",
    ),
    ("export", "to", "書き出すファイル。まだない名前"),
    ("list", "state", "状態。コンマで区切って、いくつでも"),
    (
        "find",
        "kind",
        "decision、report、doc、goal、task、question",
    ),
    (
        "changes",
        "type",
        "変化の種類。コンマで区切って、いくつでも",
    ),
    ("changes", "after", "位置。前の返事の position"),
];

/// 共通の指定 `name` の説明。同じ名前の項目がある操作でも、指定の方を示す
pub fn about_option(name: &str) -> &'static str {
    let own = COMMON.iter().find(|own| own.0 == name);
    own.map(|own| own.1).unwrap_or_default()
}

/// `op` の項目か指定 `name` の説明。なければ空
pub fn about(op: &str, name: &str) -> &'static str {
    let each = EACH.iter().find(|own| (own.0, own.1) == (op, name));
    let common = COMMON.iter().find(|own| own.0 == name);
    each.map(|own| own.2)
        .or(common.map(|own| own.1))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::OPERATIONS;

    /// どの項目にも説明があり、使わない説明はない
    #[test]
    fn every_item_is_explained() {
        let items = |own: &crate::ops::Operation| {
            [
                own.texts,
                own.numbers,
                own.flags,
                own.only_json,
                own.options,
            ]
            .concat()
        };
        for own in OPERATIONS {
            for name in items(own) {
                assert!(!about(own.name, name).is_empty(), "{} {name}", own.name);
            }
        }
        for (op, name, _) in EACH {
            let own = OPERATIONS.iter().find(|own| own.name == *op).unwrap();
            assert!(items(own).contains(name), "{op} {name}");
        }
    }
}
