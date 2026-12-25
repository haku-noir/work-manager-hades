//! 公開範囲を変える操作と、伝わり方の試験。
//!
//! 期待は、結び付きと元の関係の全体を行から先に求め、相手ごとの可否で計算する。規則の計算と
//! `View` の答えは使わない。

use std::{
    array,
    collections::{BTreeMap, BTreeSet},
    vec,
};

use super::{
    examples::*,
    flow::*,
    tasks::{no_right, why},
    *,
};

// ---- 別の判定 ----

/// 送れるか。プロバイダの4つと、`external` の限られた相手、すべての相手。
pub type Bits = [bool; 6];

pub fn bits(value: &Audience) -> Bits {
    let [a, b, c, d] = ["claude", "codex", "other", "newcomer"].map(|to| allows(value, to));
    let limited = value.external != External::None;
    [a, b, c, d, limited, value.external == External::Public]
}

/// 内容の元に挙げたものから引き継ぐ値。`old` は、操作の前の世界。
pub fn from_origin(old: &World, request: &Request, agent: bool, origin: &Origin) -> Bits {
    let given = origin.audience.iter().map(bits);
    given.fold(from_source(old, request, agent, &origin.to), all)
}

/// 元の対象から引き継ぐ値。会話の値がないとき、エージェントが挙げたなら、その対象と一緒に示す文章のうち、
/// 書いた人が読んだかもしれないものの値も合わせる（7章）。
pub fn from_source(old: &World, request: &Request, agent: bool, to: &Ref) -> Bits {
    let Ref::Wmh(obj, ..) = *to else {
        return [true; 6];
    };
    let own = bits(old.objects[&obj].audience().unwrap());
    if !agent || request.conversation != Conversation::NotGiven {
        return own;
    }
    let reads = |value: &Bits| match tasks::reader_of(request) {
        Reader::Ai(provider) => {
            let names = ["claude", "codex", "other"];
            value[names
                .iter()
                .position(|own| *own == provider.as_str())
                .unwrap_or(3)]
        }
        // どのAIか分からなければ、どれかのAIに送れるものは、読んだかもしれない
        Reader::AnyAi => value[..4].contains(&true),
        other => panic!("{other:?}"),
    };
    shown_with(old, obj)
        .into_iter()
        .filter(reads)
        .fold(own, all)
}

fn all(one: Bits, other: Bits) -> Bits {
    array::from_fn(|at| one[at] && other[at])
}

/// `of` と一緒に示す文章に、どれかのAIに送れないものがあるか。
pub fn hides_words(world: &World, of: Obj) -> bool {
    let shown = shown_with(world, of);
    shown.iter().any(|own| own[..4].contains(&false))
}

/// 文章を示せる相手。文章だけの値、書いた対象、行から求めた、一緒に読む対象の、すべてが許す相手（7章の表）。
fn text_bits(old: &World, id: TextId) -> Bits {
    let whole = |of: Obj| {
        let of = match &old.objects[&of] {
            Object::Run(own) => own.task.into(),
            _ => of,
        };
        match &old.objects[&of] {
            // 名前だけの値がなければ、何も指定しないときの値になる
            Object::Actor(own) => match &old.texts[&own.now.name].audience {
                Some(own) => bits(own),
                None => bits(&Audience {
                    ai: open(),
                    external: External::None,
                }),
            },
            other => bits(other.audience().unwrap()),
        }
    };
    let own = &old.texts[&id];
    let mut together = vec![own.of];
    // 待つ理由の文章は、待つ問いと
    let waits = old.waits.values().filter(|own| own.0.text == Some(id));
    together.extend(waits.filter_map(|own| own.0.on.map(Obj::from)));
    // 参照の中の文字は、相手と。発端は、相手を開けなくても示す
    let to = |(_, role, to): &(Obj, Role, Ref<TextId>)| match to {
        Ref::Wmh(obj, ..) if *role != Role::Source => Some(*obj),
        _ => None,
    };
    let refs = old.refs.values().chain(old.removed.values());
    let refs = refs.filter(|own| tasks::words_in(&own.2).contains(&id));
    together.extend(refs.filter_map(to));
    // 取り込み先は、取り込んだ後の版と
    let rows = old.integrations.iter().filter(|own| own.2 == id);
    together.extend(rows.filter_map(|own| to(&old.refs[&own.3])));
    // 組の題は、組の問いのすべてと
    for (group, _) in old.groups.iter().filter(|own| *own.1 == id) {
        together.extend(old.objects.values().filter_map(|own| match own {
            Object::Question(own) if own.group == Some(*group) => Some(Obj::from(own.id)),
            _ => None,
        }));
    }
    let apart = own.audience.iter().map(bits);
    apart
        .chain(together.into_iter().map(whole))
        .fold([true; 6], all)
}

/// 対象と一緒に示す文章の一つずつを、示せる相手。
fn shown_with(old: &World, obj: Obj) -> Vec<Bits> {
    let mut found: BTreeSet<TextId> = old.told_words(obj).into_iter().collect();
    let written = old.texts.values().filter(|own| own.of == obj);
    found.extend(written.map(|own| own.id));
    match &old.objects[&obj] {
        Object::Question(own) => found.extend(own.group.map(|group| old.groups[&group])),
        Object::Task(own) => {
            let live = old.acceptances.values();
            let live = live.filter(|(on, live)| *live && on.task == own.id);
            found.extend(live.filter_map(|(on, _)| on.note));
        }
        Object::Report(own) => {
            found.insert(tasks::task(old, own.task).now.title);
        }
        _ => {}
    }
    found.into_iter().map(|id| text_bits(old, id)).collect()
}

/// `of` を、直接か間接に、内容の元にしたもの。自分も含む。
pub fn made_with(old: &World, of: Obj) -> BTreeSet<Obj> {
    closure(&BTreeSet::from([of]), &pairs(old).derived)
}

/// 行から求めた、上から下への組。
struct Pairs {
    linked: Vec<(Obj, Obj)>,
    derived: Vec<(Obj, Obj)>,
}

fn pairs(world: &World) -> Pairs {
    let (mut linked, mut derived) = (Vec::new(), Vec::new());
    linked.extend(
        world
            .project_links
            .iter()
            .map(|(up, low)| (Obj::from(*up), *low)),
    );
    linked.extend(
        world
            .task_goals
            .iter()
            .map(|(low, up)| (Obj::from(*up), Obj::from(*low))),
    );
    linked.extend(
        world
            .question_links
            .iter()
            .map(|(low, up)| (Obj::from(*up), Obj::from(*low))),
    );
    for (user, role, to) in world.refs.values() {
        if let (Role::DerivedFrom | Role::MadeFrom, Ref::Wmh(source, ..)) = (role, to) {
            derived.push((*source, *user));
        }
    }
    for object in world.objects.values() {
        match object {
            Object::Task(own) => {
                linked.extend(own.now.parent.map(|up| (Obj::from(up), Obj::from(own.id))));
            }
            Object::Report(own) => {
                derived.push((own.task.into(), own.id.into()));
                derived.extend(own.corrects.map(|old| (old.into(), own.id.into())));
                for made in &world.artifact_versions {
                    let listed = own.artifacts.contains(&(made.artifact, made.version));
                    let together = made.act.op == own.made.op;
                    if listed && together && made.made_by == Some(own.run) {
                        derived.push((own.id.into(), made.artifact.into()));
                    }
                }
            }
            _ => {}
        }
    }
    Pairs { linked, derived }
}

/// `from` から組をたどって着くもの。変わらなくなるまで、全部の組を見直す。
fn closure(from: &BTreeSet<Obj>, pairs: &[(Obj, Obj)]) -> BTreeSet<Obj> {
    let mut all = from.clone();
    loop {
        let next = pairs
            .iter()
            .filter(|(up, _)| all.contains(up))
            .map(|(_, low)| *low);
        let next: BTreeSet<_> = all.iter().copied().chain(next).collect();
        if next == all {
            return all;
        }
        all = next;
    }
}

/// `root` を結んだ記録と一緒に緩めるとき、届く対象。
fn opened_by(pairs: &Pairs, root: Obj) -> BTreeSet<Obj> {
    let below = closure(&BTreeSet::from([root]), &pairs.linked);
    closure(&below, &pairs.derived)
}

fn audience(world: &World, obj: Obj) -> Option<&Audience> {
    world.objects[&obj].audience()
}

/// `turns` の対象を直接変えたとき、すべての対象があるはずの値になっているか。
///
/// `close` は、結んだ記録に新しい分を当てはめるか。`limit` は、結び付きを明記したときの、指定した値。
pub fn check_values(
    world: &World,
    old: &World,
    turns: &[(Obj, Audience)],
    close: bool,
    limit: Option<Bits>,
) {
    if turns.is_empty() {
        for obj in old.objects.keys() {
            assert_eq!(audience(world, *obj), audience(old, *obj));
        }
        return;
    }
    let pairs = pairs(old);
    let mut expected: BTreeMap<Obj, Bits> = BTreeMap::new();
    for obj in old.objects.keys() {
        expected.extend(audience(old, *obj).map(|own| (*obj, bits(own))));
    }
    // 送れなくなる分をすべて当ててから、送れるようになる分を当てる。一つの操作の値は一つなので、同じ
    // 相手が両方に出ることはない
    for (root, after) in turns {
        let (before, after) = (bits(audience(old, *root).unwrap()), bits(after));
        let here = BTreeSet::from([*root]);
        let below = if close {
            closure(&here, &pairs.linked)
        } else {
            here
        };
        for lower in below {
            let Some(own) = audience(old, lower).map(bits) else {
                continue;
            };
            // 結んだ記録には、直接変えた対象で新しい分を当てる。明記したときは、もう送れなかった分も
            let shut = |to: usize| match limit.filter(|_| lower != *root) {
                Some(limit) => !limit[to],
                None => before[to] && !after[to],
            };
            // 元にした記録には、その記録で新しく送れなくなった分だけを伝える。限られた相手に送れなければ、
            // すべての相手にも送れない
            let news = |to: usize| own[to] && (shut(to) || (to == 5 && shut(4)));
            for user in closure(&BTreeSet::from([lower]), &pairs.derived) {
                let now = expected.get_mut(&user).unwrap();
                (0..6).filter(|to| news(*to)).for_each(|to| now[to] = false);
                now[5] &= now[4];
            }
        }
    }
    for (root, after) in turns.iter().filter(|_| limit.is_some()) {
        let (before, after) = (bits(audience(old, *root).unwrap()), bits(after));
        for obj in opened_by(&pairs, *root) {
            let now = expected.get_mut(&obj).unwrap();
            (0..6)
                .filter(|to| !before[*to] && after[*to])
                .for_each(|to| now[to] = true);
            now[4] |= now[5];
        }
    }
    for (root, after) in turns {
        expected.insert(*root, bits(after));
    }
    for (obj, expected) in expected {
        assert_eq!(
            bits(audience(world, obj).unwrap()),
            expected,
            "{obj} {turns:?}"
        );
    }
}

/// 人が緩めた分。その相手に送れなくなるまで残る。
pub type Loosened = BTreeSet<(Obj, usize)>;

/// 列を始める世界で、人がもう緩めてあったもの。
pub fn loosened(world: &World) -> Loosened {
    let mut all = Loosened::new();
    for (source, user) in pairs(world).derived {
        let [up, low] = [source, user].map(|obj| bits(audience(world, obj).unwrap()));
        all.extend(
            (0..6)
                .filter(|to| low[*to] && !up[*to])
                .map(|to| (user, to)),
        );
    }
    all
}

/// WMH-26：緩むのは人が `visibility` で緩めた分だけで、それを除けば、元より緩いものはない。
pub fn check_sources(world: &World, old: &World, op: &Op, loosened: &mut Loosened) {
    for obj in world.objects.keys() {
        let Some(now) = audience(world, *obj).map(bits) else {
            continue;
        };
        let before = old.objects.get(obj).and_then(Object::audience).map(bits);
        for to in 0..6 {
            if !now[to] {
                loosened.remove(&(*obj, to));
            } else if before.is_some_and(|before| !before[to]) {
                assert!(matches!(op, Op::Visibility(_)), "{obj} {op:?}");
                loosened.insert((*obj, to));
            }
        }
    }
    for (source, user) in pairs(world).derived {
        let [up, low] = [source, user].map(|obj| bits(audience(world, obj).unwrap()));
        for to in 0..6 {
            let looser = low[to] && !up[to];
            assert!(
                !looser || loosened.contains(&(user, to)),
                "{user} {source} {to} {op:?}"
            );
        }
    }
}

/// 5章の表：公開範囲を厳しくできる人。
pub fn narrows(world: &World, who: ActorId, obj: Obj) -> bool {
    let of_task = |id: TaskId| match &world.objects[&id.into()] {
        Object::Task(own) => own.now.assignee == Some(who) || own.now.held.owner == who,
        other => panic!("{other:?}"),
    };
    let manages = |on| rights::holds(world, &world.handed, who, (on, Right::Manage, None), false);
    match &world.objects[&obj] {
        Object::Project(_) => is_admin(&world.actor(who)),
        Object::Goal(own) => manages(Node::Goal(own.id)),
        Object::Task(own) => manages(Node::Task(own.id)),
        Object::Doc(own) => manages(Node::Doc(own.id)),
        Object::Question(own) => own.now.held.requester == Some(who) || own.to == Some(who),
        Object::Report(own) => own.made.by == who || of_task(own.task),
        Object::Artifact(own) => {
            let made = world
                .artifact_versions
                .iter()
                .filter(|made| made.artifact == own.id);
            let runs = made.filter_map(|made| made.made_by);
            let mut tasks = runs.map(|run| match &world.objects[&run.into()] {
                Object::Run(own) => own.task,
                other => panic!("{other:?}"),
            });
            own.made.by == who || tasks.any(of_task)
        }
        other => panic!("{other:?}"),
    }
}

/// 通った `visibility` の、前と後を比べる。
pub fn check(
    world: &World,
    old: &World,
    request: &Request,
    change: &Visibility,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) {
    let act = outcome.act;
    let (by, judge) = (old.actor(act.by), old.actor(act.decided_by));
    assert_eq!(
        Some(act.by),
        request.given.actor_env.or(request.given.actor_arg)
    );
    assert_eq!(
        (by.now.state, judge.now.state),
        (Life::Active, Life::Active)
    );
    assert_ne!(judge.kind, ActorKind::Automation);
    let own = act.by == act.decided_by;
    let given = &request.given;
    let reader = given.reader_arg.as_ref().or(given.reader_env.as_ref());
    let reader = reader.unwrap_or(&Reader::AnyAi);

    let mut turns: Vec<(Obj, Audience)> = Vec::new();
    for (obj, expect) in &change.targets {
        // WMH-11、17
        assert!(expect.is_none_or(|rev| rev == old.objects[obj].rev()));
        let before = audience(old, *obj).unwrap();
        assert!(sends(before, reader));
        let ai = change.ai.clone().unwrap_or(before.ai.clone());
        let external = change.external.unwrap_or(before.external);
        if turns.iter().all(|(other, _)| other != obj) {
            turns.push((*obj, Audience { ai, external }));
        }
    }
    let person = judge.kind == ActorKind::Person;
    let close = change.linked.unwrap_or(person);
    let limit = (change.linked == Some(true)).then(|| {
        let value = Audience {
            ai: change.ai.clone().unwrap_or(open()),
            external: change.external.unwrap_or(External::Public),
        };
        bits(&value)
    });
    assert!(person || limit.is_none());
    check_values(world, old, &turns, close, limit);

    let targets: Vec<Obj> = turns.iter().map(|(obj, _)| *obj).collect();
    let untouched = targets
        .iter()
        .all(|obj| old.objects[obj] == world.objects[obj]);
    if limit.is_some_and(|limit| limit.contains(&false)) {
        // 下を厳しくし得るなら、相手を厳しくする権利が要る
        assert!(targets.iter().all(|obj| narrows(old, judge.id, *obj)));
    }
    // 何かが変わり、空でない理由が渡されていれば、その文章を一つだけ残す
    let changed = old.objects != world.objects;
    let given = change
        .reason
        .as_ref()
        .filter(|text| !text.trim().is_empty());
    let wanted = given.filter(|_| changed);
    let written = outcome.changes.iter().filter_map(|change| match change {
        Change::Text(text) if text.field == Field::Reason => Some(text),
        _ => None,
    });
    let written: Vec<_> = written.collect();
    let bodies = written.iter().map(|text| (&text.body, text.of));
    assert!(bodies.eq(wanted.map(|body| (body, targets[0]))));
    let reason = written.first();
    // 初めに指定した値より厳しくはならないので、知らせることはない
    assert_eq!(others(outcome), []);
    let pairs = pairs(old);
    for (root, after) in turns.iter().filter(|_| limit.is_some()) {
        // WMH-17：一緒に緩めたなら、変わらなかったものも含めて、届く対象のすべてが読めた
        if !within(after, audience(old, *root).unwrap()) {
            let mut reached = opened_by(&pairs, *root).into_iter();
            assert!(reached.all(|obj| sends(audience(old, obj).unwrap(), reader)));
        }
    }
    let mut events = Vec::new();
    let (mut items, mut unseen) = (Vec::new(), 0);
    let (mut closed, mut opened, mut told) = (false, false, [false; 2]);
    for (obj, before) in &old.objects {
        let after = &world.objects[obj];
        let direct = targets.contains(obj);
        let (Some(from), Some(to)) = (before.audience(), after.audience()) else {
            assert_eq!(before, after);
            continue;
        };
        // WMH-13：変わるのは、公開範囲と更新番号だけ
        let mut expected = before.clone();
        *expected.audience_mut().unwrap() = to.clone();
        expected.rev_mut().0 += u64::from(from != to);
        assert_eq!(expected, *after);
        if (from != to || direct) && sends(from, reader) {
            items.push((*obj, after.rev()));
        }
        if from == to {
            continue;
        }
        unseen += usize::from(!sends(from, reader));
        let reason = reason.filter(|_| direct || untouched).map(|text| text.id);
        events.push((*obj, version_of(after), from.clone(), to.clone(), reason));
        let [closes, opens] = [within(from, to), within(to, from)].map(|same| !same);
        (closed, opened) = (closed || closes, opened || opens);
        told = [
            told[0] || (closes && !direct),
            told[1] || (opens && !direct),
        ];
        // 誰が変えてよいか。伝わって厳しくなる対象には、権利は要らない
        let narrow = narrows(old, judge.id, *obj);
        assert!(
            narrow || (!direct && !opens) || (!closes && is_admin(&judge)),
            "{obj}"
        );
        if opens {
            // WMH-26：人が本人として、読めるものだけを緩める
            assert!(own && person && sends(from, reader), "{obj}");
            // 一緒に緩めたなら、指定したものも含めて、ほかの元のすべてが読めて、もう送れる
            for (source, _) in pairs
                .derived
                .iter()
                .filter(|(_, user)| user == obj && limit.is_some())
            {
                assert!(sends(audience(old, *source).unwrap(), reader), "{obj}");
                let source = bits(audience(world, *source).unwrap());
                let mut news = (0..6).filter(|at| !bits(from)[*at] && bits(to)[*at]);
                assert!(news.all(|at| source[at]), "{obj}");
            }
            let outside = old.refs.values().any(|(user, role, to)| {
                *user == *obj && *role == Role::DerivedFrom && !matches!(to, Ref::Wmh(..))
            });
            assert!(limit.is_none() || !outside, "{obj}");
        }
    }
    let happened = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => {
            assert_eq!((own.kind, own.field), (EventKind::Visibility, None));
            let (Some(Value::Audience(from)), Some(Value::Audience(to))) = (&own.from, &own.to)
            else {
                panic!("{own:?}")
            };
            Some((own.obj, own.version, from.clone(), to.clone(), own.reason))
        }
        _ => None,
    });
    let mut happened: Vec<_> = happened.collect();
    happened.sort_by_key(|own| own.0);
    assert_eq!(happened, events);
    // 相手が先で、渡された順に並ぶ
    let returned: Vec<_> = outcome
        .items
        .iter()
        .map(|item| (item.obj, item.rev))
        .collect();
    assert!(
        returned
            .iter()
            .map(|own| own.0)
            .take(targets.len())
            .eq(targets.iter().copied())
    );
    assert!(outcome.items.iter().all(|item| !item.made));
    assert_eq!(
        returned.into_iter().collect::<BTreeSet<_>>(),
        items.into_iter().collect()
    );

    // WMH-17：前から送れないものが一緒に変わったら、件数だけを示す
    assert_eq!(outcome.withheld, unseen);

    // WMH-25：代理なら、変わった相手ごとに、確かめを待つ記録が残る
    let proxies = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.decision, own.record, own.act)),
        _ => None,
    });
    let noted = |obj: &&Obj| match untouched {
        true => **obj == targets[0] && !events.is_empty(),
        false => old.objects[*obj] != world.objects[*obj],
    };
    let changed = targets.iter().filter(noted);
    let expected = changed
        .filter(|_| !own)
        .map(|obj| (*obj, Decision::Audience, None, act));
    assert!(proxies.eq(expected));
    if let Some(text) = reason {
        let told = match &request.conversation {
            Conversation::Value(ai) if by.kind == ActorKind::Agent => Some(ai),
            _ => None,
        };
        // WMH-33
        let limits = |ai: &Ai| {
            let limit = Audience {
                ai: ai.clone(),
                external: External::Public,
            };
            within(text.audience.as_ref().unwrap(), &limit)
        };
        assert!(told.is_none_or(limits));
    }
    for (name, happened) in [
        ("閉じる", closed),
        ("開く", opened),
        ("混ざる", closed && opened),
        ("結び付きで閉じる", told[0] && close),
        ("結び付きで開く", told[1]),
        ("下だけを閉じる", closed && untouched),
        ("代理で閉じる", closed && !own),
        ("送れないものも閉じる", unseen > 0),
        ("理由を残す", wanted.is_some()),
        (
            "変わらず理由を残さない",
            given.is_some() && wanted.is_none(),
        ),
    ] {
        seen.extend(happened.then(|| name.into()));
    }
}

// ---- 場面 ----

/// 管理者の人、もう一人の人、エージェント二人。
fn people() -> (World, [ActorId; 4]) {
    let mut world = World::new();
    let user = world.actors[0];
    for kind in [ActorKind::Person, ActorKind::Agent, ActorKind::Agent] {
        world.run(&by(user), &add_actor(kind, false));
    }
    let people = world.actors.clone().try_into().unwrap();
    (world, people)
}

fn change(obj: impl Into<Obj>, ai: Ai) -> Visibility {
    Visibility {
        targets: vec![(obj.into(), None)],
        ai: Some(ai),
        external: None,
        linked: None,
        reason: None,
    }
}

pub fn open() -> Ai {
    Ai::new(Permission::Allow, BTreeMap::new())
}

/// 人が、すべてを読める相手として行う。
fn sees_all(person: ActorId) -> Request {
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    request
}

fn is_denied(world: &World, obj: impl Into<Obj>, name: &str) -> bool {
    !allows(audience(world, obj.into()).unwrap(), name)
}

/// 上のTaskの下に、子のTask、問い、報告、成果物、報告を元にした文書がある。
struct Tree {
    goal: GoalId,
    task: TaskId,
    child: TaskId,
    question: QuestionId,
    report: ReportId,
    artifact: ArtifactId,
    old: ArtifactId,
    /// 報告を元にしたTaskと、その子。
    copy: TaskId,
    below_copy: TaskId,
}

fn tree(world: &mut World, owner: ActorId) -> Tree {
    let goal = world.put_goal(owner, &[]);
    let task = world.put_task(owner, None, &[goal]);
    let child = world.put_task(owner, Some(task), &[]);
    let question = world.put_question(owner, owner, &[Node::Task(child)]);
    let old = world.put_artifact(owner, &[], None);
    let (_, report, artifact) = world.put_report(child, owner, &[old]);
    let copy = world.put_task(owner, None, &[]);
    world.put_ref(copy.into(), Role::DerivedFrom, report.into());
    let below_copy = world.put_task(owner, Some(copy), &[]);
    Tree {
        goal,
        task,
        child,
        question,
        report,
        artifact,
        old,
        copy,
        below_copy,
    }
}

impl Tree {
    fn all(&self) -> [Obj; 9] {
        [
            self.goal.into(),
            self.task.into(),
            self.child.into(),
            self.question.into(),
            self.report.into(),
            self.artifact.into(),
            self.old.into(),
            self.copy.into(),
            self.below_copy.into(),
        ]
    }
}

/// WMH-32：人が厳しくすると、下のTask、問い、報告、成果物、元にした記録に伝わる。上のGoal、前から
/// あった成果物、元にした記録に結んだだけのものには、伝わらない。
#[test]
fn wmh_32_a_person_closes_what_is_below() {
    let expected = [false, true, true, true, true, true, false, true, false];
    for judged_by_proxy in [false, true] {
        let (mut world, [user, _, agent, _]) = people();
        let tree = tree(&mut world, user);
        let request = if judged_by_proxy {
            proxy(agent, user)
        } else {
            by(user)
        };
        world.run(&request, &Op::Visibility(change(tree.task, deny("codex"))));
        assert_eq!(
            tree.all().map(|obj| is_denied(&world, obj, "codex")),
            expected
        );
    }
}

/// WMH-32：`linked` を外した人と、エージェントの操作は、元にした記録にだけ伝わる。
#[test]
fn wmh_32_links_can_be_left_out() {
    let none = [false, true, false, false, false, false, false, false, false];
    let child = [false, false, true, false, true, true, false, true, false];
    for (by_agent, linked) in [(false, Some(false)), (true, None)] {
        let (mut world, [user, _, agent, _]) = people();
        let owner = if by_agent { agent } else { user };
        let tree = tree(&mut world, owner);
        for (task, expected) in [(tree.task, none), (tree.child, child)] {
            let mut world = world.clone();
            let op = Visibility {
                linked,
                ..change(task, deny("codex"))
            };
            world.run(&by(owner), &Op::Visibility(op));
            assert_eq!(
                tree.all().map(|obj| is_denied(&world, obj, "codex")),
                expected
            );
        }
    }
}

/// WMH-32：間の記録が先に送れなくなっていても、その先まで伝わる。人が緩めたほかの相手は変えない。
#[test]
fn wmh_32_a_closed_middle_does_not_stop_it() {
    let (mut world, [user, ..]) = people();
    let tree = tree(&mut world, user);
    let run = |world: &mut World, obj: Obj, ai| {
        let op = Visibility {
            linked: Some(false),
            ..change(obj, ai)
        };
        world.run(&sees_all(user), &Op::Visibility(op));
    };
    run(&mut world, tree.report.into(), deny("codex"));
    run(&mut world, tree.artifact.into(), deny("claude"));
    assert!(!is_denied(&world, tree.artifact, "codex"));
    run(&mut world, tree.child.into(), deny("codex"));
    assert!(
        is_denied(&world, tree.artifact, "codex") && is_denied(&world, tree.artifact, "claude")
    );
    // 同じ値をもう一度渡しても、人が緩めた分は戻らない
    run(&mut world, tree.artifact.into(), open());
    run(&mut world, tree.child.into(), deny("codex"));
    assert!(!is_denied(&world, tree.artifact, "codex"));
}

/// WMH-26：緩めるのは、初めはそのものだけ。`linked` を付けると、結んだ記録と元にした記録も緩める。
#[test]
fn wmh_26_a_person_opens_only_what_is_named() {
    let (mut world, [user, ..]) = people();
    let tree = tree(&mut world, user);
    world.run(&by(user), &Op::Visibility(change(tree.task, deny("codex"))));
    let only = [false, false, true, true, true, true, false, true, false];
    for (linked, expected) in [(None, only), (Some(false), only), (Some(true), [false; 9])] {
        let mut world = world.clone();
        let op = Visibility {
            linked,
            ..change(tree.task, open())
        };
        world.run(&sees_all(user), &Op::Visibility(op));
        assert_eq!(
            tree.all().map(|obj| is_denied(&world, obj, "codex")),
            expected
        );
    }
}

/// WMH-26：緩むプロバイダが一つでもあれば、権利を見る前に、本人の操作を求める。
#[test]
fn wmh_26_only_the_person_opens() {
    let (mut world, [user, other, agent, _]) = people();
    let task = world.put_task(agent, None, &[]);
    world.run(&by(agent), &Op::Visibility(change(task, deny("codex"))));
    let reads = |mut request: Request| {
        request.given.reader_env = Some(Reader::Ai(provider("claude")));
        request
    };
    for ai in [open(), deny("claude")] {
        for request in [reads(by(agent)), reads(proxy(agent, user))] {
            let reject = refused(world.decide(&request, &Op::Visibility(change(task, ai.clone()))));
            let expected = (Reason::NeedsPersonToLoosen, Code::NeedsPerson, Some(26));
            assert_eq!((reject.reason, reject.code(), reject.rule()), expected);
        }
    }
    // 二つの対象のうち、片方だけが緩むときも同じ
    let other_task = world.put_task(agent, None, &[]);
    let targets = vec![(other_task.into(), None), (task.into(), None)];
    let both = Op::Visibility(Visibility {
        targets,
        ..change(task, deny("claude"))
    });
    let reject = refused(world.decide(&reads(by(agent)), &both));
    assert_eq!(reject.reason, Reason::NeedsPersonToLoosen);
    // 管理者は緩められるが、権利がなければ、厳しくはできない
    for (person, ai, allowed) in [
        (user, open(), true),
        (user, deny("claude"), false),
        (other, open(), false),
    ] {
        let got = world.decide(&sees_all(person), &Op::Visibility(change(task, ai)));
        assert_eq!(got.is_ok(), allowed, "{got:?}");
        if !allowed {
            assert_eq!(why(got).0, no_right(Kind::Task, &[Right::Manage]));
        }
    }
}

/// 厳しくなる分と緩む分が混ざれば、それぞれの規則で伝わる。
#[test]
fn a_mixed_change_is_split_by_provider() {
    let (mut world, [user, ..]) = people();
    let tree = tree(&mut world, user);
    world.run(&by(user), &Op::Visibility(change(tree.task, deny("codex"))));
    for (linked, codex, claude) in [
        (None, true, true),
        (Some(false), true, false),
        (Some(true), false, true),
    ] {
        let mut world = world.clone();
        let op = Visibility {
            linked,
            ..change(tree.task, deny("claude"))
        };
        world.run(&sees_all(user), &Op::Visibility(op));
        assert!(!is_denied(&world, tree.task, "codex") && is_denied(&world, tree.task, "claude"));
        let child = ["codex", "claude"].map(|name| is_denied(&world, tree.child, name));
        assert_eq!(child, [codex, claude], "{linked:?}");
    }
}

/// WMH-17、26：一緒に緩める対象に、緩められないものか、読めないものがあれば、全体を断る。
#[test]
fn wmh_26_one_that_cannot_open_stops_all() {
    let (mut world, [user, other, agent, _]) = people();
    let task = world.put_task(other, None, &[]);
    let child = world.put_task(agent, Some(task), &[]);
    let shut = Op::Visibility(change(task, deny("codex")));
    world.run(&by(other), &shut);
    let op = Op::Visibility(Visibility {
        linked: Some(true),
        ..change(task, open())
    });
    let got = why(world.decide(&sees_all(other), &op));
    assert_eq!(
        got,
        (no_right(Kind::Task, &[Right::Manage]), vec![child.into()])
    );
    assert!(world.decide(&sees_all(user), &op).is_ok());

    let shut = Ai::new(Permission::Deny, BTreeMap::new());
    let mut request = by(agent);
    request.given.reader_env = Some(Reader::Ai(provider("claude")));
    world.run(&request, &Op::Visibility(change(child, shut)));
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    let reject = refused(world.decide(&request, &op));
    assert_eq!(
        (reject.reason, reject.refs),
        (Reason::Withheld, vec![(child.into(), None)])
    );
}

/// 5章の表：対象の種類ごとに、厳しくできる人。
#[test]
fn who_may_close() {
    let (mut world, [user, other, agent, worker]) = people();
    let task = world.put_task(agent, None, &[]);
    let Some(Object::Task(own)) = world.objects.get_mut(&task.into()) else {
        panic!()
    };
    own.now.assignee = Some(other);
    let (_, report, artifact) = world.put_report(task, worker, &[]);
    let alone = world.put_artifact(worker, &[], None);
    let question = world.put_question(agent, other, &[]);
    let doc = world.put_doc(worker);
    world.run(&by(user), &Op::ProjectAdd(add_project()));
    let project = world.projects[0];
    let all = [user, other, agent, worker];
    for (obj, expected) in [
        (Obj::from(task), [false, false, true, false]),
        (report.into(), [false, true, true, true]),
        (artifact.into(), [false, true, true, true]),
        (alone.into(), [false, false, false, true]),
        (question.into(), [false, true, true, false]),
        (doc.into(), [false, false, false, true]),
        (project.into(), [true, false, false, false]),
    ] {
        let op = Op::Visibility(change(obj, deny("codex")));
        let got = all.map(|who| world.decide(&by(who), &op));
        assert_eq!(got.clone().map(|own| own.is_ok()), expected, "{obj}");
        for own in got.into_iter().filter(|own| own.is_err()) {
            let rights: &[Right] = match obj.kind {
                Kind::Task | Kind::Doc => &[Right::Manage],
                _ => &[],
            };
            assert_eq!(why(own), (no_right(obj.kind, rights), vec![obj]));
        }
    }
    // 任された `manage` でも変えられる
    let manage = GrantGive {
        on: Node::Task(task),
        expect: None,
        power: Power::Right(Right::Manage),
        to: worker,
        may_delegate: false,
        on_behalf_of: None,
    };
    world.run(&by(agent), &Op::GrantGive(manage));
    let op = Op::Visibility(change(task, deny("codex")));
    assert!(world.decide(&by(worker), &op).is_ok());
}

/// WMH-17：送れない対象は、緩めるかや権利より先に断る。複数なら、どれかを示す。
#[test]
fn wmh_17_withheld_targets_come_first() {
    let (mut world, [user, _, agent, _]) = people();
    let [seen, secret] = [user; 2].map(|owner| world.put_task(owner, None, &[]));
    world.run(&by(user), &Op::Visibility(change(secret, deny("codex"))));
    let mut request = by(agent);
    request.given.reader_env = Some(Reader::Ai(provider("codex")));
    let one = Visibility {
        targets: vec![(secret.into(), Some(Rev(9)))],
        ..change(secret, open())
    };
    let two = Visibility {
        targets: vec![(seen.into(), None), (secret.into(), None)],
        ..one.clone()
    };
    for (op, refs) in [(one, vec![]), (two, vec![(secret.into(), None)])] {
        let reject = refused(world.decide(&request, &Op::Visibility(op)));
        assert_eq!((reject.reason, reject.refs), (Reason::Withheld, refs));
    }
}

/// 値を持たない対象、足りない項目を断る。変わらない指定は、何も残さない。
#[test]
fn unfit_changes_are_refused() {
    let (mut world, [user, ..]) = people();
    let task = world.put_task(user, None, &[]);
    let (run, ..) = world.put_report(task, user, &[]);
    let whole = change(task, open());
    for (op, reason) in [
        (change(run, open()), Reason::NoAudience),
        (change(user, open()), Reason::NoAudience),
        (
            Visibility {
                targets: vec![],
                ..whole.clone()
            },
            Reason::Missing(Input::Target),
        ),
        (
            Visibility {
                ai: None,
                ..whole.clone()
            },
            Reason::Missing(Input::Ai),
        ),
    ] {
        let reject = refused(world.decide(&by(user), &Op::Visibility(op)));
        assert_eq!((reject.reason, reject.code()), (reason, Code::InvalidInput));
    }
    let stale = Visibility {
        targets: vec![(task.into(), Some(Rev(7)))],
        ..change(task, deny("codex"))
    };
    let reject = refused(world.decide(&by(user), &Op::Visibility(stale)));
    assert_eq!(reject.reason, Reason::Changed { now: Rev(1) });
    let outcome = world.run(&by(user), &Op::Visibility(whole));
    assert_eq!((outcome.changes, outcome.items.len()), (vec![], 1));
}

/// WMH-33：理由の文章だけに、会話の値を合わせる。対象の値は、指定したとおりにする。
#[test]
fn wmh_33_a_reason_has_its_own_value() {
    let (mut world, [_, _, agent, _]) = people();
    let task = world.put_task(agent, None, &[]);
    let mut request = by(agent);
    request.conversation = Conversation::Value(deny("claude"));
    let op = Visibility {
        reason: Some("理由".into()),
        ..change(task, deny("codex"))
    };
    let outcome = world.run(&request, &Op::Visibility(op));
    let reason = outcome.changes.iter().find_map(|change| match change {
        Change::Text(text) => text.audience.clone(),
        _ => None,
    });
    assert_eq!(reason.unwrap().ai, deny("claude"));
    assert_eq!(audience(&world, task.into()).unwrap().ai, deny("codex"));
}

/// エージェントが自分の判断で変えるときは、結んだ記録に当てはめられない。人の判断の代理ならできる。
#[test]
fn only_a_person_reaches_the_links() {
    let (mut world, [user, _, agent, other]) = people();
    let tree = tree(&mut world, agent);
    let give = GrantGive {
        on: Node::Task(tree.task),
        expect: None,
        power: Power::Right(Right::Manage),
        to: user,
        may_delegate: false,
        on_behalf_of: None,
    };
    world.run(&by(agent), &Op::GrantGive(give));
    let op = |linked| {
        Op::Visibility(Visibility {
            linked: Some(linked),
            ..change(tree.task, deny("codex"))
        })
    };
    let reject = refused(world.decide(&by(agent), &op(true)));
    assert_eq!(reject.code(), Code::NeedsPerson);
    assert!(world.decide(&by(agent), &op(false)).is_ok());
    world.run(&proxy(other, user), &op(true));
    assert!(is_denied(&world, tree.child, "codex"));
}

/// 人が `linked` を明記すると、もう送れなかった分も、結んだ記録に当てはめる。省けば、新しい分だけ。
#[test]
fn an_explicit_link_reaches_what_was_already_closed() {
    let (mut world, [user, other, agent, _]) = people();
    let tree = tree(&mut world, user);
    // 下の対象を元にした記録は、下で新しく送れなくなった分だけを受け取る
    let copy = world.put_task(user, None, &[]);
    world.put_ref(copy.into(), Role::DerivedFrom, tree.child.into());
    let only = |obj: Obj| Visibility {
        linked: Some(false),
        ..change(obj, deny("codex"))
    };
    for obj in [Obj::from(tree.task), tree.question.into()] {
        world.run(&by(user), &Op::Visibility(only(obj)));
    }
    let quoted = world.put_task(user, None, &[]);
    world.put_ref(quoted.into(), Role::DerivedFrom, tree.question.into());
    let op = |linked| Visibility {
        linked,
        reason: Some("理由".into()),
        ..change(tree.task, deny("codex"))
    };
    let mut quiet = world.clone();
    let outcome = quiet.run(&sees_all(user), &Op::Visibility(op(None)));
    assert_eq!(outcome.changes, []);

    let mut request = proxy(agent, user);
    request.given.reader_env = Some(Reader::Ai(provider("claude")));
    let outcome = world.run(&request, &Op::Visibility(op(Some(true))));
    let closed = [
        tree.child.into(),
        tree.report.into(),
        tree.copy.into(),
        copy.into(),
    ];
    assert_eq!(
        closed.map(|obj: Obj| is_denied(&world, obj, "codex")),
        [true; 4]
    );
    assert!(!is_denied(&world, quoted, "codex"));
    // 相手そのものは変わらなくても、返し、代理の記録と理由を残す
    assert_eq!(
        (outcome.items[0].obj, outcome.items[0].rev),
        (tree.task.into(), Rev(2))
    );
    let (mut proxies, mut reasons) = (Vec::new(), 0);
    for change in &outcome.changes {
        match change {
            Change::Add(Fixed::Proxy(own)) => proxies.push(own.obj),
            Change::Event(own) => reasons += usize::from(own.reason.is_some()),
            _ => {}
        }
    }
    assert_eq!(proxies, [tree.task.into()]);
    assert!(reasons > 0);

    // 対象そのものが変わらなくても、下を厳しくするには、厳しくする権利が要る
    let theirs = world.put_task(other, None, &[]);
    world.put_task(other, Some(theirs), &[]);
    world.run(&by(other), &Op::Visibility(only(theirs.into())));
    let op = Visibility {
        linked: Some(true),
        ..change(theirs, deny("codex"))
    };
    let got = why(world.decide(&sees_all(user), &Op::Visibility(op.clone())));
    assert_eq!(
        got,
        (no_right(Kind::Task, &[Right::Manage]), vec![theirs.into()])
    );
    assert!(world.decide(&sees_all(other), &Op::Visibility(op)).is_ok());
}

/// WMH-26：一緒に緩める記録に、まだ送れないほかの元があれば、全体を断る。そのものだけなら通す。
#[test]
fn wmh_26_another_closed_source_stops_the_opening() {
    let (mut world, [user, ..]) = people();
    let [root, secret, both] = [user; 3].map(|owner| world.put_task(owner, None, &[]));
    for source in [root, secret] {
        world.put_ref(both.into(), Role::DerivedFrom, source.into());
        world.run(
            &sees_all(user),
            &Op::Visibility(change(source, deny("codex"))),
        );
    }
    let open_all = |targets: &[TaskId]| {
        Op::Visibility(Visibility {
            targets: targets.iter().map(|id| ((*id).into(), None)).collect(),
            linked: Some(true),
            ..change(root, open())
        })
    };
    let reject = refused(world.decide(&sees_all(user), &open_all(&[root])));
    assert_eq!((reject.code(), reject.rule()), (Code::Blocked, Some(26)));
    assert_eq!(reject.refs, [(both.into(), None)]);
    // もう片方の元も一緒に緩めるか、結び付きを付けずにそのものを指定すれば、通る
    let alone = Op::Visibility(change(both, open()));
    for op in [open_all(&[root, secret]), alone] {
        let got = world.decide(&sees_all(user), &op);
        assert!(got.is_ok(), "{got:?}");
    }
    // 元が送れるようになった後なら、通る
    let mut later = world.clone();
    later.run(&sees_all(user), &Op::Visibility(change(secret, open())));
    assert!(later.decide(&sees_all(user), &open_all(&[root])).is_ok());
    // ほかの製品の元は、今の値を確かめられない
    later.put_outside_ref(
        both.into(),
        Role::DerivedFrom,
        "kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1",
    );
    let reject = refused(later.decide(&sees_all(user), &open_all(&[root])));
    assert_eq!(reject.refs, [(both.into(), None)]);
}

// ---- 送れない記録と、一緒に緩める確かめ ----

/// 対象の `ai` だけを、操作を通さずに置き換える。
fn set(world: &mut World, obj: impl Into<Obj>, ai: Ai) {
    let object = world.objects.get_mut(&obj.into()).unwrap();
    object.audience_mut().unwrap().ai = ai;
}

fn deny_all(names: &[&str]) -> Ai {
    let own = names.iter().map(|name| (provider(name), Permission::Deny));
    Ai::new(Permission::Allow, own.collect())
}

/// 人が、`claude` に読ませて行う。
fn for_claude(person: ActorId) -> Request {
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    request
}

/// 結んだ記録と一緒に緩める操作。
fn open_linked(targets: &[TaskId]) -> Visibility {
    Visibility {
        targets: targets.iter().map(|id| ((*id).into(), None)).collect(),
        linked: Some(true),
        ..change(targets[0], open())
    }
}

/// WMH-17：一緒に緩めるとき、届く先に読めない記録があれば、その値がどうでも同じに断る。
#[test]
fn wmh_17_a_withheld_link_is_refused_whatever_its_value() {
    let (mut world, [user, ..]) = people();
    let parent = world.put_task(user, None, &[]);
    let child = world.put_task(user, Some(parent), &[]);
    let copy = world.put_task(user, None, &[]);
    world.put_ref(copy.into(), Role::DerivedFrom, child.into());
    set(&mut world, parent, deny("codex"));
    for withheld in [child, copy] {
        for names in [&["claude"][..], &["claude", "codex"]] {
            let mut world = world.clone();
            set(&mut world, withheld, deny_all(names));
            let op = Op::Visibility(open_linked(&[parent]));
            let reject = refused(world.decide(&for_claude(user), &op));
            let expected = (Reason::Withheld, vec![(withheld.into(), None)]);
            assert_eq!((reject.reason, reject.refs), expected, "{names:?}");
        }
    }
}

/// WMH-17、26：読めないほかの元は、値を確かめられないものとして断る。答えに、その値は表れない。
#[test]
fn wmh_17_a_withheld_source_is_refused_whatever_its_value() {
    let (mut world, [user, ..]) = people();
    let [root, secret, both] = [user; 3].map(|owner| world.put_task(owner, None, &[]));
    for source in [root, secret] {
        world.put_ref(both.into(), Role::DerivedFrom, source.into());
    }
    for closed in [root, both] {
        set(&mut world, closed, deny("codex"));
    }
    for names in [&["claude"][..], &["claude", "codex"]] {
        set(&mut world, secret, deny_all(names));
        for targets in [&[root][..], &[root, both]] {
            let op = Op::Visibility(open_linked(targets));
            let reject = refused(world.decide(&for_claude(user), &op));
            let expected = (Reason::SourceStillClosed, vec![(both.into(), None)]);
            assert_eq!((reject.reason, reject.refs), expected, "{names:?}");
        }
    }
}

/// WMH-26：一緒に緩めるときは、指定した対象も、まだ送れないほかの元があれば断る。`linked` を
/// 付けずに指定すれば、そのものだけを緩める。
#[test]
fn wmh_26_naming_a_record_does_not_skip_its_sources() {
    let (mut world, [user, ..]) = people();
    let [root, secret, both, below] = [user; 4].map(|owner| world.put_task(owner, None, &[]));
    for (low, up) in [(both, root), (both, secret), (below, both)] {
        world.put_ref(low.into(), Role::DerivedFrom, up.into());
    }
    let mut outside = world.clone();
    for (world, closed) in [
        (&mut world, &[root, secret, both, below][..]),
        (&mut outside, &[root, both, below]),
    ] {
        for obj in closed {
            set(world, *obj, deny("codex"));
        }
    }
    outside.put_outside_ref(
        both.into(),
        Role::DerivedFrom,
        "kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1",
    );
    for world in [&mut world, &mut outside] {
        for targets in [&[root][..], &[root, both], &[both, root], &[both]] {
            let op = Op::Visibility(open_linked(targets));
            let reject = refused(world.decide(&sees_all(user), &op));
            let expected = (Reason::SourceStillClosed, vec![(both.into(), None)]);
            assert_eq!((reject.reason, reject.refs), expected, "{targets:?}");
        }
        let one_by_one = Visibility {
            linked: None,
            ..open_linked(&[root, both])
        };
        world.run(&sees_all(user), &Op::Visibility(one_by_one));
        assert!(!is_denied(world, both, "codex") && is_denied(world, below, "codex"));
    }
}

/// WMH-26、32：結んだ記録がもう送れなければ、それを元にした記録に、人が緩めた分は残る。
#[test]
fn wmh_26_a_closed_link_leaves_what_a_person_opened() {
    let (mut world, [user, ..]) = people();
    let tree = tree(&mut world, user);
    set(&mut world, tree.child, deny("codex"));
    // `linked` を省いても、明記しても、二度に分けても、同じになる
    for steps in [
        &[None][..],
        &[Some(true)],
        &[Some(false), Some(true)],
        &[Some(false), None],
    ] {
        let mut world = world.clone();
        for linked in steps {
            let op = Visibility {
                linked: *linked,
                ..change(tree.task, deny("codex"))
            };
            world.run(&sees_all(user), &Op::Visibility(op));
        }
        for (obj, closed) in [
            (Obj::from(tree.task), true),
            (tree.child.into(), true),
            (tree.report.into(), false),
            (tree.artifact.into(), false),
        ] {
            assert_eq!(is_denied(&world, obj, "codex"), closed, "{obj} {steps:?}");
        }
    }
    // 結んだ記録と、直接変えた対象の両方を元にした記録には、直接変えた分が伝わる
    world.put_ref(tree.report.into(), Role::DerivedFrom, tree.task.into());
    world.run(&by(user), &Op::Visibility(change(tree.task, deny("codex"))));
    assert!(is_denied(&world, tree.artifact, "codex"));
}

/// WMH-26、33：作った元からも、内容の元と同じに引き継ぐ。
#[test]
fn wmh_26_33_made_from_carries_words() {
    scenes::made_from_carries_words(&mut World::team());
}

/// WMH-26、33：一つの理由を、どの対象の履歴から読んでも、同じに引き継ぐ。
#[test]
fn wmh_26_33_shared_reasons_are_carried() {
    scenes::shared_reasons_are_carried(&mut World::team());
}

/// WMH-26、33：操作の発端の中の文字も、変えた対象のどれを元にしても、引き継ぐ。
#[test]
fn wmh_26_33_shared_sources_are_carried() {
    scenes::shared_sources_are_carried(&mut World::team());
}

/// WMH-17、26：送れない組の題の値は、引き継がない。
#[test]
fn wmh_17_26_group_titles_are_carried_when_shown() {
    scenes::group_titles_are_carried_when_shown(&mut World::team());
}

/// WMH-26、33：Taskに示す受入の注記と、報告に示すTaskの題の値も、引き継ぐ。
#[test]
fn wmh_26_33_notes_and_titles_are_carried() {
    scenes::notes_and_titles_are_carried(&mut World::team());
}

/// WMH-17、26：一緒に読める必要のある対象が読めなければ、文章のあることは、値にも知らせにも表れない。
#[test]
fn wmh_17_26_words_along_unseen_partners_are_not_carried() {
    scenes::words_along_unseen_partners_are_not_carried(&mut World::team());
}
