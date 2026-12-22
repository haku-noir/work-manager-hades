use std::{convert::Infallible, vec};

use super::*;
use crate::change::*;

/// 何もない状態。
struct Empty;

impl View for Empty {
    type Error = Infallible;

    fn object(&self, _: Obj) -> Result<Option<Object>, Infallible> {
        Ok(None)
    }

    fn admins(&self) -> Result<Vec<ActorId>, Infallible> {
        Ok(Vec::new())
    }

    fn same_text(&self, _: TextId, _: &str) -> Result<bool, Infallible> {
        Ok(false)
    }
}

fn id(number: u128) -> Ulid {
    Ulid::from_bits(number)
}

fn act() -> Act {
    let by = ActorId(id(1));
    Act {
        by,
        decided_by: by,
        channel: Channel::Cli,
        source: None,
        at: Time(1),
        op: OpId(id(100)),
    }
}

fn actor_now(admin: bool, rev: u32) -> ActorNow {
    ActorNow {
        name: TextId(id(50)),
        admin,
        state: Life::Active,
        rev: Rev(rev),
    }
}

fn actor(number: u128, admin: bool) -> Object {
    Object::Actor(Actor {
        id: ActorId(id(number)),
        kind: ActorKind::Person,
        made: act(),
        now: actor_now(admin, 1),
    })
}

fn put(number: u128, admin: bool) -> Change {
    Change::Put(Row::Actor(ActorId(id(number)), actor_now(admin, 2)))
}

fn text(number: u128, body: &str) -> Change {
    Change::Text(NewText {
        id: TextId(id(number)),
        of: ActorId(id(1)).into(),
        field: Field::Title,
        body: body.into(),
        audience: None,
    })
}

fn object(view: &impl View<Error = Infallible>, number: u128) -> Option<Object> {
    view.object(ActorId(id(number)).into()).unwrap()
}

/// 後の段が、前の段の変更を読める。元の状態は変わらない。
#[test]
fn later_steps_see_earlier_changes() {
    let mut base = Overlay::new(&Empty);
    let made = [
        text(50, "古い名前"),
        Change::Make(actor(1, true)),
        Change::Make(actor(2, true)),
    ];
    made.iter()
        .for_each(|change| base.push(change.clone()).unwrap());

    let mut over = Overlay::new(&base);
    let changes = vec![
        put(1, false),
        Change::Make(actor(3, true)),
        text(51, "新しい名前"),
    ];
    changes
        .iter()
        .for_each(|change| over.push(change.clone()).unwrap());

    let Some(Object::Actor(first)) = object(&over, 1) else {
        panic!()
    };
    assert_eq!(
        (first.now.admin, first.now.rev, first.made),
        (false, Rev(2), act())
    );
    assert_eq!(over.admins().unwrap(), [2, 3].map(|n| ActorId(id(n))));
    assert!(over.same_text(TextId(id(50)), "古い名前").unwrap());
    assert!(over.same_text(TextId(id(51)), "新しい名前").unwrap());
    assert!(!over.same_text(TextId(id(51)), "古い名前").unwrap());
    assert_eq!(object(&over, 2), Some(actor(2, true)));
    assert_eq!(object(&over, 4), None);

    assert_eq!(object(&base, 1), Some(actor(1, true)));
    assert_eq!(object(&base, 3), None);
    assert_eq!(base.admins().unwrap(), [1, 2].map(|n| ActorId(id(n))));
    assert_eq!(over.into_changes(), changes);
}

/// WMH-13：作ったときに決まる分は、置き換えられない。違う対象の行も受けない。
#[test]
fn putting_a_row_changes_only_the_present() {
    let mut object = actor(1, true);
    assert!(object.set(Row::Actor(ActorId(id(1)), actor_now(false, 2))));
    let Object::Actor(own) = &object else {
        panic!()
    };
    let whole = Actor {
        now: actor_now(false, 2),
        ..match actor(1, true) {
            Object::Actor(first) => first,
            _ => panic!(),
        }
    };
    assert_eq!(*own, whole);

    let before = object.clone();
    assert!(!object.set(Row::Actor(ActorId(id(2)), actor_now(true, 3))));
    let run = RunNow {
        state: RunState::Failed,
        ended_at: None,
        rev: Rev(3),
    };
    assert!(!object.set(Row::Run(RunId(id(1)), run)));
    assert_eq!(object, before);
}

#[test]
#[should_panic(expected = "ない対象を置き換えた")]
fn a_missing_object_is_not_replaced() {
    Overlay::new(&Empty).push(put(1, true)).unwrap();
}

#[test]
#[should_panic(expected = "もうある対象を作った")]
fn an_object_is_not_made_twice() {
    let mut base = Overlay::new(&Empty);
    base.push(Change::Make(actor(1, true))).unwrap();
    Overlay::new(&base)
        .push(Change::Make(actor(1, true)))
        .unwrap();
}

/// 読み出しの失敗は、そのまま返る。
#[test]
fn a_failed_read_is_passed_on() {
    struct Broken;
    impl View for Broken {
        type Error = &'static str;
        fn object(&self, _: Obj) -> Result<Option<Object>, Self::Error> {
            Err("object")
        }
        fn admins(&self) -> Result<Vec<ActorId>, Self::Error> {
            Err("admins")
        }
        fn same_text(&self, _: TextId, _: &str) -> Result<bool, Self::Error> {
            Err("text")
        }
    }
    let mut over = Overlay::new(&Broken);
    assert_eq!(over.push(put(1, true)), Err("object"));
    assert_eq!(over.push(Change::Make(actor(1, true))), Err("object"));
    assert_eq!(over.admins(), Err("admins"));
    assert_eq!(over.same_text(TextId(id(1)), ""), Err("text"));
    assert_eq!(over.into_changes(), []);
}
