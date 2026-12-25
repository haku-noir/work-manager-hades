//! 権利の試験。場面の名前は、`model/README.md` の反例に合わせる。

use std::{collections::BTreeMap, vec};

use super::{
    examples::*,
    tasks::{no_right, why},
    *,
};
use crate::rights::*;

// ---- 別の判定：持っている人から、元の持ち主へさかのぼる ----

type Rows = BTreeMap<Ulid, (Handed, bool)>;

/// `who` から任せた人をさかのぼり、`root` に着くか。同じ行は二度通らない。
fn traces(
    rows: &Rows,
    who: ActorId,
    root: ActorId,
    key: Key,
    pass: bool,
    used: &mut Vec<Ulid>,
) -> bool {
    who == root
        || rows.iter().any(|(id, (own, live))| {
            let Handed::Grant(own) = own else {
                return false;
            };
            let same = (own.on, own.right, own.on_behalf_of) == key && own.to == who;
            if !live || !same || (pass && !own.may_delegate) || used.contains(id) {
                return false;
            }
            used.push(*id);
            let found = traces(rows, own.act.decided_by, root, key, true, used);
            used.pop();
            found
        })
}

type Key = (Node, Right, Option<ActorId>);

pub fn owner_of(world: &World, on: Node) -> ActorId {
    match &world.objects[&on.into()] {
        Object::Goal(own) => own.now.held.owner,
        Object::Task(own) => own.now.held.owner,
        Object::Doc(own) => own.now.held.owner,
        other => panic!("{other:?}"),
    }
}

fn root_of(world: &World, (on, _, asked): Key) -> ActorId {
    asked.unwrap_or_else(|| owner_of(world, on))
}

/// 対象ごとにある権利。`docs/detail.md` の5章の表。
fn listed(on: Node) -> &'static [Right] {
    match on {
        Node::Goal(_) => &[Right::Manage, Right::Plan, Right::Achieve, Right::Answer],
        Node::Task(_) => &[Right::Manage, Right::Plan, Right::Accept, Right::Answer],
        Node::Doc(_) => &[Right::Manage],
    }
}

/// `pass` なら、さらに任せてよいか。
pub fn holds(world: &World, rows: &Rows, who: ActorId, key: Key, pass: bool) -> bool {
    listed(key.0).contains(&key.1)
        && traces(rows, who, root_of(world, key), key, pass, &mut Vec::new())
}

pub fn above(world: &World, on: Node) -> Vec<Node> {
    let mut all = vec![on];
    world
        .above(on)
        .unwrap()
        .into_iter()
        .for_each(|on| all.extend(above(world, on)));
    all
}

/// 組をたどって `from` から `to` に着くか。
pub fn trusts(pairs: &[(ActorId, ActorId)], from: ActorId, to: ActorId, depth: usize) -> bool {
    pairs
        .iter()
        .any(|(a, b)| *a == from && (*b == to || (depth > 0 && trusts(pairs, *b, to, depth - 1))))
}

/// 許しを出せるか。`rows` と `pairs` は、その時の権利と、任せた組。
pub fn permits(
    world: &World,
    rows: &Rows,
    pairs: &[(ActorId, ActorId)],
    giver: ActorId,
    to: ActorId,
    task: TaskId,
) -> bool {
    let (own, on) = (world.actor(giver), Node::Task(task));
    let admin = own.kind == ActorKind::Person && own.now.admin && own.now.state == Life::Active;
    let upper = above(world, on)
        .iter()
        .any(|on| owner_of(world, *on) == giver);
    let stands = upper || holds(world, rows, giver, (on, Right::Accept, None), true);
    let entrusted = own.kind == ActorKind::Agent && trusts(pairs, to, giver, 6);
    giver != to && (admin || (stands && !entrusted))
}

/// 権利の操作で、変わるはずのもの。
pub struct Expected {
    pub on: Node,
    pub from: Option<Value>,
    pub to: Option<Value>,
    pub reason: Option<TextId>,
}

/// 権利の操作が通ったとき、していた条件を確かめ、保存する行を入力と比べる。
pub fn check_rights(world: &World, old: &World, op: &Op, outcome: &Outcome) -> Expected {
    let act = outcome.act;
    let (by, judge) = (act.by, act.decided_by);
    let rows: Vec<_> = outcome
        .changes
        .iter()
        .filter(|change| match change {
            Change::Add(Fixed::Ref { .. } | Fixed::Proxy(_)) => false,
            Change::Add(_) | Change::End(_) => true,
            _ => false,
        })
        .cloned()
        .collect();
    match op {
        Op::GrantGive(give) => {
            assert_eq!(world.actor(give.to).now.state, Life::Active);
            let id = outcome.grant.unwrap();
            let both = [judge, give.to].map(|id| world.actor(id).kind == ActorKind::Agent);
            let mut expected = Vec::new();
            match (give.power, give.on) {
                (Power::Right(right), on) => {
                    // WMH-8、9：任せた人は、さらに任せてよい権利を持っていた
                    let asked = give.on_behalf_of.unwrap_or(judge);
                    let asked = (right == Right::Answer).then_some(asked);
                    assert!(holds(old, &old.handed, judge, (on, right, asked), true));
                    expected.push(Change::Add(Fixed::Grant(Grant {
                        id: GrantId(id),
                        on,
                        right,
                        to: give.to,
                        may_delegate: give.may_delegate,
                        on_behalf_of: asked,
                        act,
                    })));
                    let (from, to, by) = (judge, give.to, EntrustedBy::Grant);
                    if both == [true; 2] && !old.entrusted.contains(&(from, to)) {
                        expected.push(Change::Add(Fixed::Entrustment { from, to, by, act }));
                    }
                }
                (Power::OwnResults, Node::Task(task)) => {
                    // WMH-22：許した人と、代わりに書いた人
                    let pairs = &old.entrusted;
                    assert!(permits(old, &old.handed, pairs, judge, give.to, task));
                    assert!(by == judge || (by != give.to && !trusts(pairs, give.to, by, 6)));
                    assert!(both[1]);
                    let (id, to) = (PermitId(id), give.to);
                    expected.push(Change::Add(Fixed::Permit(Permit { id, task, to, act })));
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(rows, expected);
            Expected {
                on: give.on,
                from: None,
                to: Some(Value::Record(id)),
                reason: None,
            }
        }
        Op::GrantRevoke(revoke) => {
            let (own, live) = &old.handed[&revoke.grant];
            assert!(*live && !world.handed[&revoke.grant].1);
            let reason = outcome.changes.iter().find_map(|change| match change {
                Change::Text(text) if text.field == Field::Reason => Some(text),
                _ => None,
            });
            assert_eq!(reason.map(|text| &text.body), revoke.reason.as_ref());
            assert!(reason.is_none_or(|text| text.of == own.on().into()));
            let reason = reason.map(|text| text.id);
            let (root, end) = match own {
                Handed::Grant(own) => {
                    let root = root_of(old, (own.on, own.right, own.on_behalf_of));
                    let id = own.id;
                    (root, End::Grant { id, reason, act })
                }
                Handed::Permit(own) => {
                    let id = own.id;
                    let root = owner_of(old, Node::Task(own.task));
                    (root, End::Permit { id, reason, act })
                }
            };
            assert!([own.from(), own.to(), root].contains(&judge));
            assert_eq!(rows, [Change::End(end)]);
            assert_eq!(outcome.grant, None);
            Expected {
                on: own.on(),
                from: Some(Value::Record(revoke.grant)),
                to: None,
                reason,
            }
        }
        Op::GrantTakeOver(take) => {
            assert_eq!((by, owner_of(world, take.on)), (judge, judge));
            assert_eq!((rows, outcome.grant), (vec![], None));
            let id = |id: ActorId| Some(Value::Obj(id.into()));
            Expected {
                on: take.on,
                from: id(owner_of(old, take.on)),
                to: id(judge),
                reason: None,
            }
        }
        other => panic!("{other:?}"),
    }
}

/// 規則の答えが、さかのぼる判定と、どのActorについても同じか。
pub fn check_answers(world: &World, on: Node) {
    for who in &world.actors {
        for right in [Right::Manage, Right::Plan, Right::Accept, Right::Achieve] {
            let expected = holds(world, &world.handed, *who, (on, right, None), false);
            assert_eq!(
                may(world, *who, right, on),
                Ok(expected),
                "{who:?} {right:?} {on:?}"
            );
            // 持つ人を並べても、同じ人になる
            let all = holders(world, right, on).unwrap();
            assert_eq!(all.contains(who), expected, "{who:?} {right:?} {on:?}");
            assert_eq!(
                all.iter().collect::<std::collections::BTreeSet<_>>().len(),
                all.len()
            );
            assert!(all.is_empty() || all[0] == owner_of(world, on));
        }
    }
    for own in world.live().filter(|own| own.on() == on) {
        let expected = match own {
            Handed::Grant(own) => holds(
                world,
                &world.handed,
                own.from(),
                (own.on, own.right, own.on_behalf_of),
                true,
            ),
            Handed::Permit(own) => {
                let giver = own.act.decided_by;
                permits(
                    world,
                    &world.handed,
                    &world.entrusted,
                    giver,
                    own.to,
                    own.task,
                )
            }
        };
        assert_eq!(in_force(world, own.id()), Ok(expected), "{own:?}");
    }
}

// ---- 場面 ----

/// 管理者の人が一人と、エージェント三人。
fn people() -> (World, [ActorId; 4]) {
    let mut world = World::new();
    let user = world.actors[0];
    for _ in 0..3 {
        world.run(&by(user), &add_actor(ActorKind::Agent, false));
    }
    let people = world.actors.clone().try_into().unwrap();
    (world, people)
}

pub fn give(on: Node, power: Power, to: ActorId) -> GrantGive {
    GrantGive {
        on,
        expect: None,
        power,
        to,
        may_delegate: false,
        on_behalf_of: None,
    }
}

/// さらに任せてよいとして任せる。
pub fn pass(on: Node, right: Right, to: ActorId) -> Op {
    Op::GrantGive(GrantGive {
        may_delegate: true,
        ..give(on, Power::Right(right), to)
    })
}

fn permit(task: TaskId, to: ActorId) -> Op {
    Op::GrantGive(give(Node::Task(task), Power::OwnResults, to))
}

fn revoke(grant: Ulid) -> Op {
    Op::GrantRevoke(GrantRevoke {
        grant,
        expect: None,
        reason: Some("理由".into()),
    })
}

/// 記録を足す前は通り、足した後は `reason` で断る。
fn refused_after(
    world: &mut World,
    op: &Op,
    by_: ActorId,
    reason: Reason,
    step: impl FnOnce(&mut World),
) {
    let before = world.decide(&by(by_), op);
    assert!(before.is_ok(), "{before:?}");
    step(world);
    assert_eq!(refused(world.decide(&by(by_), op)).reason, reason);
}

/// WMH-9：互いに任せ合った二人の権利は、元が取り消せば残らない。
#[test]
fn wmh_9_two_who_entrust_each_other_lose_the_right() {
    let (mut world, [user, a, b, c]) = people();
    let task = world.put_task(user, None, &[]);
    let on = Node::Task(task);
    let first = world
        .run(&by(user), &pass(on, Right::Plan, a))
        .grant
        .unwrap();
    let mut chain = vec![first];
    for (from, to) in [(a, b), (b, a), (b, c)] {
        chain.extend(world.run(&by(from), &pass(on, Right::Plan, to)).grant);
    }
    let all = |world: &World| [a, b, c].map(|who| may(world, who, Right::Plan, on).unwrap());
    assert_eq!(all(&world), [true; 3]);
    world.run(&by(user), &revoke(first));
    assert_eq!(all(&world), [false; 3]);
    for id in &chain[1..] {
        assert_eq!(in_force(&world, *id), Ok(false));
    }
    let more = Op::GrantGive(give(on, Power::Right(Right::Plan), c));
    assert_eq!(why(world.decide(&by(b), &more)).0, no_pass(Right::Plan));
}

/// WMH-8：任せた範囲を超えて、さらに任せられない。ほかの権利にも、上や下の対象にも広がらない。
#[test]
fn wmh_8_a_right_does_not_spread() {
    let (mut world, [user, a, b, _]) = people();
    let upper = world.put_task(user, None, &[]);
    let lower = world.put_task(user, Some(upper), &[]);
    let on = Node::Task(upper);
    world.run(
        &by(user),
        &Op::GrantGive(give(on, Power::Right(Right::Plan), a)),
    );
    assert_eq!(may(&world, a, Right::Plan, on), Ok(true));
    assert_eq!(may(&world, a, Right::Accept, on), Ok(false));
    assert_eq!(may(&world, a, Right::Plan, Node::Task(lower)), Ok(false));
    let reject = refused(world.decide(&by(a), &pass(on, Right::Plan, b)));
    assert_eq!(
        (reject.code(), reject.rule()),
        (Code::NotPermitted, Some(8))
    );
    let got = why(world.decide(&by(a), &pass(on, Right::Plan, b)));
    assert_eq!(got, (no_pass(Right::Plan), vec![upper.into()]));
}

#[test]
fn wmh_8_lacking_rights_are_told() {
    scenes::lacking_rights_are_told(&mut World::team());
}

#[test]
fn wmh_17_unseen_owners_are_not_told() {
    scenes::unseen_owners_are_not_told(&mut World::team());
}

#[test]
fn refusals_name_the_target() {
    scenes::refusals_name_the_target(&mut World::team());
}

/// Taskの権利を、さらに任せてよいとされていない。
fn no_pass(right: Right) -> Reason {
    let rights: &[Right] = match right {
        Right::Plan => &[Right::Plan],
        other => panic!("{other:?}"),
    };
    let Reason::NotEntrusted(own) = no_right(Kind::Task, rights) else {
        panic!()
    };
    Reason::NotEntrusted(Needed {
        to_pass: true,
        ..own
    })
}

/// WMH-22：権利を渡した相手からは、許可を受けられない。
#[test]
fn wmh_22_one_given_a_right_cannot_permit() {
    let (mut world, [_, lead, sub, _]) = people();
    let goal = world.put_goal(sub, &[]);
    let task = world.put_task(lead, None, &[goal]);
    let op = permit(task, lead);
    refused_after(&mut world, &op, sub, Reason::PermitNotAllowed, |world| {
        let grant = world
            .run(&by(lead), &pass(Node::Task(task), Right::Plan, sub))
            .grant;
        // 取り消しても、一度でも任せたことは変わらない
        world.run(&by(lead), &revoke(grant.unwrap()));
    });
}

/// WMH-22：担当に決めた相手からは、許可を受けられない。
#[test]
fn wmh_22_one_assigned_cannot_permit() {
    let (mut world, [user, lead, sub, _]) = people();
    let goal = world.put_goal(sub, &[]);
    let on = Node::Task(world.put_task(user, None, &[]));
    let task = world.put_task(lead, None, &[goal]);
    let pairs = assigning(&world, on, lead, sub).unwrap();
    assert_eq!(pairs, [(lead, sub)]);
    refused_after(
        &mut world,
        &permit(task, lead),
        sub,
        Reason::PermitNotAllowed,
        |world| {
            world.put_entrusted(&pairs, EntrustedBy::Assignment);
        },
    );
}

/// WMH-22：自分が決定権者のTaskを、相手が自分で引き受けたときも、任せたことになる。
#[test]
fn wmh_22_the_owner_entrusts_one_who_takes_the_task() {
    let (mut world, [user, lead, sub, _]) = people();
    let task = world.put_task(lead, None, &[]);
    let goal = world.put_goal(lead, &[]);
    let of_user = world.put_task(user, None, &[]);
    assert_eq!(
        assigning(&world, Node::Task(task), sub, sub),
        Ok(vec![(lead, sub)])
    );
    assert_eq!(assigning(&world, Node::Goal(goal), sub, sub), Ok(vec![]));
    assert_eq!(assigning(&world, Node::Task(of_user), sub, sub), Ok(vec![]));
    assert_eq!(assigning(&world, Node::Task(task), lead, user), Ok(vec![]));
}

/// WMH-22：自分の対象の下に置いた相手からは、許可を受けられない。
#[test]
fn wmh_22_one_placed_below_cannot_permit() {
    let (mut world, [_, lead, sub, other]) = people();
    let lower = world.put_goal(sub, &[]);
    let middle = world.put_goal(other, &[lower]);
    let task = world.put_task(lead, None, &[lower]);
    let top = world.put_goal(lead, &[]);
    let below = owners_below(&world, Node::Goal(middle)).unwrap();
    assert_eq!(below, [lead, sub, other].into());
    let pairs = placing(&world, Node::Goal(top), &below).unwrap();
    assert_eq!(pairs, [(lead, sub), (lead, other)]);
    refused_after(
        &mut world,
        &permit(task, lead),
        sub,
        Reason::PermitNotAllowed,
        |world| {
            world.put_entrusted(&pairs, EntrustedBy::Below);
        },
    );
    // 上のすべての決定権者から、任せたことになる
    let pairs = placing(&world, Node::Goal(lower), &[lead].into()).unwrap();
    assert_eq!(pairs, [(sub, lead), (other, lead)]);
}

/// WMH-22：間に別のエージェントを挟んでも、任せた相手に数える。人を通った先は数えない。
#[test]
fn wmh_22_one_reached_through_agents_cannot_permit() {
    let (mut world, [user, lead, sub, other]) = people();
    let goal = world.put_goal(other, &[]);
    let task = world.put_task(lead, None, &[goal]);
    let [of_lead, of_sub, of_user] =
        [lead, sub, user].map(|owner| Node::Task(world.put_task(owner, None, &[])));
    let op = permit(task, lead);
    world.run(&by(lead), &pass(of_lead, Right::Plan, user));
    world.run(&by(user), &pass(of_user, Right::Plan, other));
    refused_after(&mut world, &op, other, Reason::PermitNotAllowed, |world| {
        world.run(&by(lead), &pass(of_lead, Right::Plan, sub));
        world.run(&by(sub), &pass(of_sub, Right::Plan, other));
    });
}

/// WMH-22：許される本人と、本人が任せた相手は、人の許しとして書けない。
#[test]
fn wmh_22_the_permit_is_recorded_by_others() {
    let (mut world, [user, lead, sub, other]) = people();
    let task = world.put_task(user, None, &[]);
    let of_lead = Node::Task(world.put_task(lead, None, &[]));
    assert!(world.decide(&proxy(sub, user), &permit(task, lead)).is_ok());
    world.run(&by(lead), &pass(of_lead, Right::Plan, sub));
    for recorder in [lead, sub] {
        let reject = refused(world.decide(&proxy(recorder, user), &permit(task, lead)));
        let expected = (Reason::PermitRecorder, Code::NeedsPerson, Some(22));
        assert_eq!((reject.reason, reject.code(), reject.rule()), expected);
    }
    let outcome = world.run(&proxy(other, user), &permit(task, lead));
    let proxies = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some((own.decision, own.record)),
        _ => None,
    });
    assert_eq!(
        proxies.collect::<Vec<_>>(),
        [(Decision::Permit, outcome.grant)]
    );
    // 自分には許せない
    let own = world.put_task(lead, None, &[]);
    let reject = refused(world.decide(&by(lead), &permit(own, lead)));
    assert_eq!(
        (reject.reason, reject.rule()),
        (Reason::PermitNotAllowed, Some(22))
    );
}

/// WMH-22：許した後に、許した人が任せた相手になるか、立場を失えば、許可は効かない。
#[test]
fn wmh_22_the_permit_is_checked_again() {
    let (mut world, [user, lead, sub, other]) = people();
    let goals = [sub, other].map(|owner| world.put_goal(owner, &[]));
    let task = world.put_task(user, None, &goals);
    let of_lead = Node::Task(world.put_task(lead, None, &[]));
    let [first, second] =
        [sub, other].map(|giver| world.run(&by(giver), &permit(task, lead)).grant.unwrap());
    let both = |world: &World| [first, second].map(|id| in_force(world, id).unwrap());
    assert_eq!(both(&world), [true, true]);
    world.run(&by(lead), &pass(of_lead, Right::Plan, sub));
    assert_eq!(both(&world), [false, true]);
    let on = Node::Goal(goals[1]);
    world.run(
        &by(user),
        &Op::GrantTakeOver(GrantTakeOver { on, expect: None }),
    );
    assert_eq!(both(&world), [false, false]);
}

/// WMH-22：受入をさらに任せてよいとされた相手は、許可を出せる。受入を任されただけでは出せない。
#[test]
fn wmh_22_a_delegate_may_permit() {
    let (mut world, [user, director, lead, _]) = people();
    let task = world.put_task(user, None, &[]);
    let accept = give(Node::Task(task), Power::Right(Right::Accept), director);
    let grant = world.run(&by(user), &Op::GrantGive(accept)).grant.unwrap();
    let refusal = refused(world.decide(&by(director), &permit(task, lead)));
    assert_eq!(refusal.reason, Reason::PermitNotAllowed);
    world.run(&by(user), &revoke(grant));
    world.run(&by(user), &pass(Node::Task(task), Right::Accept, director));
    assert!(world.decide(&by(director), &permit(task, lead)).is_ok());
    // 人は、許可がなくても受け入れてよい
    world.run(&by(user), &add_actor(ActorKind::Person, false));
    let person = *world.actors.last().unwrap();
    let refusal = refused(world.decide(&by(user), &permit(task, person)));
    assert_eq!(refusal.reason, Reason::PermitNotNeeded);
}

/// WMH-21：宛先が認めた相手が答えられる。質問した側と、質問した側を通った相手はできない。
#[test]
fn wmh_21_the_asker_does_not_answer() {
    let (mut world, [user, lead, sub, other]) = people();
    let goal = world.put_goal(user, &[]);
    let task = world.put_task(lead, None, &[goal]);
    let linked = [Node::Task(world.put_task(lead, Some(task), &[]))];
    let on = Node::Goal(goal);
    world.run(&by(user), &pass(on, Right::Answer, lead));
    let further = GrantGive {
        on_behalf_of: Some(user),
        ..give(on, Power::Right(Right::Answer), sub)
    };
    world.run(&by(lead), &Op::GrantGive(further));
    let answers = |who, asked, askers: &[ActorId]| {
        answer_reaches(&world, who, asked, &linked, askers).unwrap()
    };
    // 上のGoalで任された分が、下のTaskの問いにも効く
    assert_eq!(
        [user, lead, sub].map(|who| answers(who, user, &[other])),
        [true; 3]
    );
    assert!(!answers(other, user, &[]));
    // 起票者か依頼者なら、自分も、自分が任せた相手もできない
    for askers in [[lead, other], [other, lead]] {
        assert_eq!(
            [lead, sub].map(|who| answers(who, user, &askers)),
            [false; 2]
        );
    }
    assert!(!answers(sub, user, &[sub]));
    // 宛先なら、質問した側でもよい。ほかの人宛てには効かない
    assert!(answers(user, user, &[user]));
    assert!(!answers(lead, other, &[]));
    assert_eq!(may(&world, lead, Right::Answer, on), Ok(false));
}

/// WMH-9、21：自分宛てを任せた相手に、ほかの人宛ての分は渡らない。
#[test]
fn wmh_21_an_answer_right_stays_with_its_asked_person() {
    let (mut world, [user, lead, sub, other]) = people();
    let on = Node::Task(world.put_task(user, None, &[]));
    world.run(&by(user), &pass(on, Right::Answer, lead));
    world.run(&by(lead), &pass(on, Right::Answer, sub));
    let answers = |asked| answer_reaches(&world, sub, asked, &[on], &[]).unwrap();
    assert_eq!([lead, user].map(answers), [true, false]);
    for (asked, allowed) in [(lead, true), (user, false)] {
        let further = GrantGive {
            on_behalf_of: Some(asked),
            ..give(on, Power::Right(Right::Answer), other)
        };
        let got = world.decide(&by(sub), &Op::GrantGive(further));
        assert_eq!(got.is_ok(), allowed, "{got:?}");
    }
}

/// 引き取ると、前の決定権者が任せた分は止まる。管理者が、本人として行う。
#[test]
fn a_take_over_stops_the_old_rights() {
    let (mut world, [user, lead, sub, _]) = people();
    let on = Node::Task(world.put_task(lead, None, &[]));
    world.run(&by(lead), &pass(on, Right::Plan, sub));
    let take = Op::GrantTakeOver(GrantTakeOver {
        on,
        expect: Some(Rev(2)),
    });
    for request in [by(sub), proxy(sub, user)] {
        assert_eq!(
            refused(world.decide(&request, &take)).reason,
            Reason::NeedsPerson
        );
    }
    let outcome = world.run(&by(user), &take);
    assert_eq!((outcome.items[0].rev, outcome.items.len()), (Rev(3), 1));
    let plan = |who| may(&world, who, Right::Plan, on).unwrap();
    assert_eq!([user, lead, sub].map(plan), [true, false, false]);
    let Object::Task(own) = &world.objects[&on.into()] else {
        panic!()
    };
    assert_eq!(own.now.held.requester, Some(lead));
    // もう決定権者なら、何も変わらない
    let again = Op::GrantTakeOver(GrantTakeOver { on, expect: None });
    assert_eq!(world.run(&by(user), &again).changes, []);
}

/// 任せた人と元の持ち主が取り消せて、受け取った人は返せる。一度だけ。
#[test]
fn who_may_revoke() {
    let (mut world, [user, a, b, c]) = people();
    let on = Node::Task(world.put_task(user, None, &[]));
    world.run(&by(user), &pass(on, Right::Plan, a));
    world.run(&by(user), &pass(on, Right::Plan, c));
    let grant = world.run(&by(a), &pass(on, Right::Plan, b)).grant.unwrap();
    assert_eq!(
        why(world.decide(&by(c), &revoke(grant))),
        (no_right(Kind::Task, &[]), vec![on.into()])
    );
    for who in [a, b, user] {
        assert!(world.decide(&by(who), &revoke(grant)).is_ok());
    }
    world.run(&by(b), &revoke(grant));
    assert_eq!(
        refused(world.decide(&by(a), &revoke(grant))).reason,
        Reason::AlreadyEnded
    );
    assert_eq!(
        why(world.decide(&by(c), &revoke(grant))),
        (no_right(Kind::Task, &[]), vec![on.into()])
    );
    // `answer` の元の持ち主は、対象の決定権者ではなく、宛先
    let of_a = pass(on, Right::Answer, b);
    let grant = world.run(&by(a), &of_a).grant.unwrap();
    assert_eq!(
        why(world.decide(&by(user), &revoke(grant))),
        (no_right(Kind::Task, &[]), vec![on.into()])
    );
    assert!(world.decide(&by(a), &revoke(grant)).is_ok());
}

/// 合わない指定、重ねて任せること、活動を終えた相手を断る。
#[test]
fn unfit_gifts_are_refused() {
    let (mut world, [user, a, b, _]) = people();
    let goal = Node::Goal(world.put_goal(user, &[]));
    let task = Node::Task(world.put_task(user, None, &[]));
    let doc = Node::Doc(world.put_doc(user));
    let right = Power::Right;
    for (on, power) in [
        (goal, right(Right::Accept)),
        (task, right(Right::Achieve)),
        (doc, right(Right::Plan)),
        (doc, right(Right::Answer)),
        (goal, Power::OwnResults),
        (doc, Power::OwnResults),
    ] {
        let reject = refused(world.decide(&by(user), &Op::GrantGive(give(on, power, a))));
        assert_eq!(
            (reject.reason, reject.code()),
            (Reason::Unfit(Input::Right), Code::InvalidInput)
        );
    }
    let further = GrantGive {
        may_delegate: true,
        ..give(task, Power::OwnResults, a)
    };
    let behalf = GrantGive {
        on_behalf_of: Some(b),
        ..give(task, right(Right::Plan), a)
    };
    world.run(&by(user), &pass(task, Right::Plan, a));
    world.run(&by(user), &retire(b));
    for (request, op, reason) in [
        (
            by(user),
            Op::GrantGive(further),
            Reason::Unfit(Input::MayDelegate),
        ),
        (
            by(user),
            Op::GrantGive(behalf),
            Reason::Unfit(Input::OnBehalfOf),
        ),
        (by(user), pass(task, Right::Plan, a), Reason::AlreadyGiven),
        (
            by(user),
            pass(task, Right::Plan, user),
            Reason::AlreadyHolds,
        ),
        (by(a), pass(task, Right::Plan, user), Reason::AlreadyHolds),
        (by(user), pass(task, Right::Plan, b), Reason::RetiredActor),
    ] {
        assert_eq!(
            refused(world.decide(&request, &op)).reason,
            reason,
            "{op:?}"
        );
    }
    for power in [Power::OwnResults]
        .into_iter()
        .chain(Right::ALL.iter().copied().map(right))
    {
        assert_eq!(Power::from_name(power.name()), Some(power));
    }
}

/// WMH-17：送れない対象、相手、宛先は、権利や状態より先に断る。
#[test]
fn wmh_17_withheld_targets_and_people_come_first() {
    let (mut world, [user, a, b, _]) = people();
    let mut named = by(a);
    named.conversation = Conversation::Value(deny("codex"));
    world.run(&named, &add_actor(ActorKind::Agent, false));
    let hidden = *world.actors.last().unwrap();
    let on = Node::Task(world.put_task(user, None, &[]));
    let secret = Node::Task(world.put_task(user, None, &[]));
    let grant = world
        .run(&by(user), &pass(secret, Right::Plan, a))
        .grant
        .unwrap();
    let Some(Object::Task(own)) = world.objects.get_mut(&secret.into()) else {
        panic!()
    };
    own.now.held.audience.ai = deny("codex");
    let behalf = GrantGive {
        on_behalf_of: Some(hidden),
        ..give(on, Power::Right(Right::Answer), a)
    };
    let mut request = by(b);
    request.given.reader_env = Some(Reader::Ai(provider("codex")));
    let take = GrantTakeOver {
        on: secret,
        expect: Some(Rev(9)),
    };
    for (op, about) in [
        (pass(secret, Right::Plan, a), Some(secret.into())),
        (pass(on, Right::Plan, hidden), Some(hidden.into())),
        (Op::GrantGive(behalf), Some(hidden.into())),
        (Op::GrantTakeOver(take), Some(secret.into())),
        (revoke(grant), None),
    ] {
        let reject = refused(world.decide(&request, &op));
        let refs: Vec<_> = about.map(|on: Obj| (on, None)).into_iter().collect();
        assert_eq!(
            (reject.reason, reject.refs),
            (Reason::Withheld, refs),
            "{op:?}"
        );
    }
}

/// WMH-41：全部の書き出し、控えをほかの場所へ書くこと、控えから戻すこと、本文の消去は、人が
/// 本人として行う。
#[test]
fn wmh_41_some_operations_need_the_person() {
    let (world, [admin, person, agent, automation]) = team();
    use Special::*;
    let needs_all = (Code::NeedsPerson, Some(41));
    let not_admin = (Code::NotPermitted, Some(8));
    let (own, others) = ([person], [person, agent]);
    let [own, others] = [&own[..], &others].map(|authors| Redact { authors });
    for (special, by_admin, by_person, by_others) in [
        (Backup, None, None, None),
        (BackupElsewhere, None, None, Some(needs_all)),
        (Export, None, None, Some(needs_all)),
        (Restore, None, Some(not_admin), Some(needs_all)),
        (own, None, None, Some((Code::NeedsPerson, Some(25)))),
        (
            others,
            None,
            Some(not_admin),
            Some((Code::NeedsPerson, Some(25))),
        ),
    ] {
        let ask = |request: &Request| match authorize(
            &world,
            &request.given,
            request.decided_by,
            special,
        ) {
            Ok(own) => {
                assert_eq!(Some(own.id), request.given.actor_arg);
                Ok(())
            }
            Err(Stop::Reject(own)) => Err((own.code(), own.rule())),
            Err(other) => panic!("{other:?}"),
        };
        for (who, expected) in [
            (admin, by_admin),
            (person, by_person),
            (agent, by_others),
            (automation, by_others),
        ] {
            assert_eq!(
                ask(&by(who)),
                expected.map_or(Ok(()), Err),
                "{special:?} {who:?}"
            );
        }
        assert!(ask(&proxy(agent, admin)).is_err());
        assert!(ask(&proxy(admin, person)).is_err());
        let nobody = Request {
            given: Given::default(),
            ..by(admin)
        };
        assert_eq!(ask(&nobody), Err((Code::InvalidInput, None)));
    }
}

/// WMH-17：`answer` の宛先は、省いても、明記したときと同じに確かめる。
#[test]
fn wmh_17_an_omitted_asked_person_is_checked() {
    let (mut world, [user, a, b, _]) = people();
    let mut named = by(a);
    named.conversation = Conversation::Value(deny("codex"));
    world.run(&named, &add_actor(ActorKind::Agent, false));
    let hidden = *world.actors.last().unwrap();
    let on = Node::Task(world.put_task(user, None, &[]));
    for on_behalf_of in [None, Some(hidden)] {
        let answer = give(on, Power::Right(Right::Answer), b);
        let op = Op::GrantGive(GrantGive {
            on_behalf_of,
            ..answer
        });
        for (name, withheld) in [("codex", true), ("claude", false)] {
            let mut request = by(hidden);
            request.given.reader_env = Some(Reader::Ai(provider(name)));
            let got = world.decide(&request, &op);
            if withheld {
                let reject = refused(got);
                let refs = vec![(hidden.into(), None)];
                assert_eq!((reject.reason, reject.refs), (Reason::Withheld, refs));
            } else {
                assert!(got.is_ok(), "{got:?}");
            }
        }
    }
}

/// WMH-9：取り消した権利と許可は、効かないと答える。
#[test]
fn wmh_9_an_ended_right_is_not_in_force() {
    let (mut world, [user, a, _, _]) = people();
    let task = world.put_task(user, None, &[]);
    let on = Node::Task(task);
    for op in [
        pass(on, Right::Accept, a),
        pass(on, Right::Answer, a),
        permit(task, a),
    ] {
        let id = world.run(&by(user), &op).grant.unwrap();
        assert!(in_force(&world, id).unwrap(), "{op:?}");
        world.run(&by(user), &revoke(id));
        assert!(!in_force(&world, id).unwrap(), "{op:?}");
    }
}

/// WMH-11：取り消すときも、読んだ後に変わっていれば断る。
#[test]
fn wmh_11_a_revoke_checks_the_number() {
    let (mut world, [user, a, b, _]) = people();
    let on = Node::Task(world.put_task(user, None, &[]));
    let grant = world
        .run(&by(user), &pass(on, Right::Plan, a))
        .grant
        .unwrap();
    world.run(&by(user), &pass(on, Right::Plan, b));
    let revoke = |expect| {
        let (expect, reason) = (Some(Rev(expect)), None);
        Op::GrantRevoke(GrantRevoke {
            grant,
            expect,
            reason,
        })
    };
    let reject = refused(world.decide(&by(user), &revoke(2)));
    assert_eq!(reject.reason, Reason::Changed { now: Rev(3) });
    // 権利のない人には、今の番号を知らせない
    let got = why(world.decide(&by(b), &revoke(2)));
    assert_eq!(got, (no_right(Kind::Task, &[]), vec![on.into()]));
    assert_eq!(world.run(&by(user), &revoke(3)).items[0].rev, Rev(4));
}

/// WMH-8：対象にない権利は、決定権者も持たない。
#[test]
fn wmh_8_only_the_rights_of_the_kind_exist() {
    let (mut world, [user, ..]) = people();
    let goal = Node::Goal(world.put_goal(user, &[]));
    let task = Node::Task(world.put_task(user, None, &[]));
    let doc = Node::Doc(world.put_doc(user));
    let held = |on| {
        let rights = Right::ALL
            .iter()
            .filter(|right| may(&world, user, **right, on).unwrap());
        rights.copied().collect::<Vec<_>>()
    };
    assert_eq!(held(goal), [Right::Manage, Right::Plan, Right::Achieve]);
    assert_eq!(held(task), [Right::Manage, Right::Plan, Right::Accept]);
    assert_eq!(held(doc), [Right::Manage]);
}

/// WMH-25：代理で取り消した記録は、取り消した行を指す。新しく作った権利のIDは返さない。
#[test]
fn wmh_25_a_proxy_names_the_ended_right() {
    let (mut world, [user, a, b, _]) = people();
    let task = world.put_task(user, None, &[]);
    for op in [pass(Node::Task(task), Right::Plan, a), permit(task, a)] {
        let id = world.run(&by(user), &op).grant.unwrap();
        let outcome = world.run(&proxy(b, user), &revoke(id));
        let records = outcome.changes.iter().filter_map(|change| match change {
            Change::Add(Fixed::Proxy(own)) => Some((own.decision, own.record)),
            _ => None,
        });
        assert_eq!(records.collect::<Vec<_>>(), [(Decision::Revoke, Some(id))]);
        assert_eq!(outcome.grant, None);
    }
}

/// 頼んだものと違う対象が返れば、その対象の権利で通さずに止まる。
#[test]
fn a_swapped_object_stops() {
    let (mut world, [user, a, b, _]) = people();
    let [task, other] = [user, a].map(|owner| world.put_task(owner, None, &[]));
    let on = Node::Task(task);
    let grant = world
        .run(&by(user), &pass(on, Right::Plan, b))
        .grant
        .unwrap();
    let object = world.objects[&other.into()].clone();
    world.objects.insert(task.into(), object);
    let take = Op::GrantTakeOver(GrantTakeOver { on, expect: None });
    for (request, op) in [
        (by(a), pass(on, Right::Plan, b)),
        (by(a), permit(task, b)),
        (by(b), revoke(grant)),
        (by(user), take),
    ] {
        let got = world.decide(&request, &op);
        assert!(matches!(got, Err(Stop::Broken(_))), "{got:?} {op:?}");
    }
    assert!(matches!(
        may(&world, a, Right::Plan, on),
        Err(Stop::Broken(_))
    ));
}

/// 消す文章がなければ、消去は通さない。
#[test]
fn an_empty_erasure_is_refused() {
    let (world, [admin, person, ..]) = team();
    for who in [admin, person] {
        let got = authorize(
            &world,
            &by(who).given,
            None,
            Special::Redact { authors: &[] },
        );
        let Err(Stop::Reject(reject)) = got else {
            panic!("{got:?}")
        };
        assert_eq!(reject.reason, Reason::NothingToErase);
    }
}
