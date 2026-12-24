//! 文章の列の一覧の、行ごとの試験。読めないものがあるとき、文章のあることが、元にして書いたものに表れない。

use std::{collections::BTreeSet, format, string::String, vec};

use super::{runs, scenes::deny_all, *};

/// 文章を足した世界と、その文章を一緒に示す対象、示すときに読める必要のある、ほかの対象。
struct Placed {
    world: World,
    origin: Obj,
    partners: Vec<Obj>,
}

const TEXT: TextId = TextId(Ulid::from_bits(9_000_001));
const REF: RefId = RefId(Ulid::from_bits(9_000_002));

/// 種類ごとに、添えた文章のない対象を二つずつ置いた世界。値は、どれも制限がない。
fn plain() -> (World, Vec<[Obj; 2]>) {
    let mut world = World::with_nodes();
    let [person, agent] = [0, 2].map(|at| world.actors[at]);
    let mut pairs: Vec<[Obj; 2]> = vec![];
    pairs.push([0, 1].map(|_| world.put_goal(person, &[]).into()));
    pairs.push([0, 1].map(|_| world.put_task(person, None, &[]).into()));
    pairs.push([0, 1].map(|_| world.put_doc(person).into()));
    pairs.push([0, 1].map(|_| world.put_question(person, person, &[]).into()));
    pairs.push([0, 1].map(|_| world.put_artifact(person, &[], None).into()));
    pairs.push([0, 1].map(|_| {
        world.run(&by(person), &Op::ProjectAdd(add_project()));
        Obj::from(*world.projects.last().unwrap())
    }));
    pairs.push([0, 1].map(|_| {
        let task = world.put_fixed_task(person, Some(agent), TaskState::InProgress);
        let report = runs::told(Reported::Task(task, None), Ending::Succeeded);
        world.run(&by(agent), &Op::RunReport(report)).items[1].obj
    }));
    (world, pairs)
}

fn words(of: Obj, field: Field, ai: Ai) -> NewText {
    NewText {
        id: TEXT,
        of,
        field,
        body: "架空の文章".into(),
        audience: Some(Audience {
            ai,
            external: External::Public,
        }),
    }
}

/// `row` の列が指す文章を、`of` に足す。
fn place(world: &World, row: &TextColumn, [of, other]: [Obj; 2], field: Field, ai: Ai) -> Placed {
    let mut world = world.clone();
    world.texts.insert(TEXT, words(of, field, ai));
    let act = world.act(world.actors[0]);
    let doc = Obj::from(world.put_doc(world.actors[0]));
    let mut partners = vec![];
    let to = Ref::Wmh(doc, None, None);
    match row.needs.unwrap() {
        Needs::Nothing => {}
        Needs::Target => {
            // WMHの対象を指すのは、箇所の文字だけ
            if row.column == "refs.spot_text" {
                let to = Ref::Wmh(doc, None, Some(Spot::Text(TEXT)));
                world.refs.insert(REF, (of, Role::Related, to));
                partners.push(doc);
            }
        }
        Needs::Question => {
            let question = world.put_question(world.actors[0], world.actors[0], &[]);
            let wait = Wait {
                id: WaitId(Ulid::from_bits(9_000_003)),
                task: TaskId(of.id),
                on: Some(question),
                text: Some(TEXT),
                blocks: false,
                act,
            };
            world.waits.insert(wait.id, (wait, true));
            partners.push(question.into());
        }
        Needs::Integrated => {
            world.refs.insert(REF, (of, Role::IntegratedAs, to));
            let version = Ver::new(1).unwrap();
            let row = (ArtifactId(of.id), version, TEXT, REF);
            world.integrations.push(row);
            partners.push(doc);
        }
        Needs::Group => {
            let group = GroupId(Ulid::from_bits(9_000_004));
            for obj in [of, other] {
                let Some(Object::Question(own)) = world.objects.get_mut(&obj) else {
                    panic!()
                };
                own.group = Some(group);
            }
            world.groups.insert(group, TEXT);
            partners.push(other);
        }
    }
    Placed {
        world,
        origin: of,
        partners,
    }
}

fn shut(world: &mut World, obj: Obj, name: &str) {
    let own = world.objects.get_mut(&obj).unwrap().audience_mut();
    own.unwrap().ai = deny(name);
}

fn open_ai() -> Ai {
    deny_all(&[])
}

/// 足した文章と、それを指す行のない世界で書いたもの。
fn without(world: &World, origin: Obj) -> (Audience, Vec<Warning>) {
    let mut world = world.clone();
    world.texts.remove(&TEXT);
    world.refs.remove(&REF);
    world.waits.retain(|_, own| own.0.text != Some(TEXT));
    world.integrations.retain(|own| own.2 != TEXT);
    world.reasons.retain(|own| own.1 != TEXT);
    for own in world.objects.values_mut() {
        if let Object::Question(own) = own {
            own.group = own.group.filter(|id| world.groups[id] != TEXT);
        }
    }
    world.groups.retain(|_, own| *own != TEXT);
    derived(&world, origin)
}

/// `origin` を元に、名前を渡した相手向けに書いたものの値と、知らせ。
fn derived(world: &World, origin: Obj) -> (Audience, Vec<Warning>) {
    let mut world = world.clone();
    let mut request = by(world.actors[2]);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    let add = ArtifactAdd {
        title: "題".into(),
        summary: None,
        kind: "図".into(),
        content: ArtifactContent::default(),
        ai: None,
        external: None,
        derived_from: vec![Origin {
            to: Ref::Wmh(origin, None, None),
            audience: None,
        }],
    };
    let outcome = world.run(&request, &Op::ArtifactAdd(add));
    let own = world.objects[&outcome.items[0].obj].audience();
    let mut warnings = outcome.warnings;
    // 作ったもののIDは、世界ごとに違う
    warnings.iter_mut().for_each(|own| own.obj = None);
    (own.unwrap().clone(), warnings)
}

/// WMH-17、26：一覧の行ごとに、文章、書いた対象、一緒に読む対象のどれか一つでも読めなければ、文章がないときと
/// 同じになる。どれも読めれば、引き継ぐ。
#[test]
fn wmh_17_26_no_row_tells_of_unseen_words() {
    let (plain, pairs) = plain();
    let mut checked: BTreeSet<&str> = BTreeSet::new();
    let mut hidden: BTreeSet<String> = BTreeSet::new();
    for row in TEXT_COLUMNS.iter().filter(|own| own.needs.is_some()) {
        let fits = pairs.iter().filter(|own| row.of.contains(&own[0].kind));
        for (pair, field) in fits.flat_map(|pair| row.fields.iter().map(move |own| (*pair, *own))) {
            let place = |ai| place(&plain, row, pair, field, ai);
            let about = format!("{} {:?}", row.column, pair[0].kind);
            // すべて読めれば、文章の値と、一緒に読む対象の値を引き継ぐ
            let mut open = place(deny("d"));
            let got = derived(&open.world, open.origin);
            assert_eq!(got.0.ai, deny("d"), "{about}");
            assert_eq!(got.1.len(), 1, "{about}");
            if let [partner] = open.partners[..] {
                shut(&mut open.world, partner, "x");
                let got = derived(&open.world, open.origin).0.ai;
                assert_eq!(got, deny_all(&["d", "x"]), "{about}");
            }
            // 文章だけの値がなくても、一緒に読む対象の値は引き継ぐ
            open.world.texts.get_mut(&TEXT).unwrap().audience = None;
            let got = derived(&open.world, open.origin).0.ai;
            let along: &[&str] = if open.partners.is_empty() {
                &[]
            } else {
                &["x"]
            };
            assert_eq!(got, deny_all(along), "{about}");
            // 文章の値が `claude` に送れない
            let own = place(deny("claude"));
            let expected = without(&own.world, own.origin);
            assert_eq!(derived(&own.world, own.origin), expected, "{about}");
            assert_eq!(expected.0.ai, deny_all(&[]), "{about}");
            hidden.insert(format!("{about} 文章"));
            // 一緒に読む対象が `claude` に送れない
            for at in 0..open.partners.len() {
                for ai in [Some(deny("d")), Some(deny_all(&["codex", "d"])), None] {
                    let mut own = place(ai.clone().unwrap_or(open_ai()));
                    if ai.is_none() {
                        own.world.texts.get_mut(&TEXT).unwrap().audience = None;
                    }
                    shut(&mut own.world, own.partners[at], "claude");
                    let expected = without(&own.world, own.origin);
                    assert_eq!(derived(&own.world, own.origin), expected, "{about}");
                    assert_eq!(expected.0.ai, deny_all(&[]), "{about}");
                }
                hidden.insert(format!("{about} 相手"));
            }
            // 書いた対象が `claude` に送れず、読めるほかの対象の履歴が、文章を指している
            for ai in [deny("d"), deny_all(&[])] {
                let mut own = place(ai);
                let from = pairs
                    .iter()
                    .map(|own| own[0])
                    .find(|to| to.kind != own.origin.kind);
                let from = from.unwrap();
                own.world.reasons.insert((from, TEXT));
                let open = derived(&own.world, from).0.ai;
                shut(&mut own.world, own.origin, "claude");
                let expected = without(&own.world, from);
                assert_eq!(derived(&own.world, from), expected, "{about}");
                assert_eq!(expected.0.ai, deny_all(&[]), "{about}");
                // 読めるときは、数えている
                let words = own.world.texts[&TEXT].audience.as_ref().unwrap();
                assert_eq!(open, words.ai, "{about}");
            }
            checked.insert(row.column);
        }
    }
    let left = TEXT_COLUMNS.iter().filter(|own| own.needs.is_some());
    let left: Vec<_> = left
        .map(|own| own.column)
        .filter(|own| !checked.contains(own))
        .collect();
    // Actorは内容の元にできず、名前は、その人と一緒にだけ示す
    assert_eq!(left, ["actors.name"]);
    let along = hidden.iter().filter(|own| own.ends_with("相手")).count();
    // 参照は種類ごとに七つ、待つ理由、取り込み先、組の題
    assert_eq!(along, 7 + 3, "{hidden:?}");
}
