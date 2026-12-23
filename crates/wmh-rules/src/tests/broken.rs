//! 壊れた保存の内容、読み出しの失敗、重なるIDを渡しても、止まるだけで落ちない。

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

use proptest::{collection::vec as many, prelude::*};

use super::*;

/// 正しい世界の写しに、手を加えたもの。
struct Broken {
    objects: BTreeMap<Obj, Object>,
    admins: Vec<ActorId>,
    derived: Vec<(Obj, Obj)>,
    /// あと何回で読み出しに失敗するか。
    left: Cell<usize>,
}

impl Broken {
    fn read<T>(&self, value: T) -> Result<T, &'static str> {
        self.left.set(self.left.get().wrapping_sub(1));
        match self.left.get() {
            0 => Err("読めない"),
            _ => Ok(value),
        }
    }
}

impl View for Broken {
    type Error = &'static str;

    fn object(&self, obj: Obj) -> Result<Option<Object>, Self::Error> {
        self.read(self.objects.get(&obj).cloned())
    }

    fn is_empty(&self) -> Result<bool, Self::Error> {
        self.read(self.objects.is_empty())
    }

    fn text_audience(&self, id: TextId) -> Result<TextAudience, Self::Error> {
        self.read(match id.0.bits() % 16 {
            0 => TextAudience::Missing,
            1 => TextAudience::Own(Audience::closed()),
            _ => TextAudience::Follows,
        })
    }

    fn admins(&self) -> Result<Vec<ActorId>, Self::Error> {
        self.read(self.admins.clone())
    }

    fn same_text(&self, id: TextId, _: &str) -> Result<bool, Self::Error> {
        self.read(id.0.bits().is_multiple_of(2))
    }

    fn derived(&self, of: Obj) -> Result<Vec<Obj>, Self::Error> {
        let users = self.derived.iter().filter(|(source, _)| *source == of);
        self.read(users.map(|(_, user)| *user).collect())
    }

    fn grants(&self, _: Node) -> Result<Vec<Grant>, Self::Error> {
        self.read(Vec::new())
    }

    fn permits(&self, _: TaskId) -> Result<Vec<Permit>, Self::Error> {
        self.read(Vec::new())
    }

    fn handed(&self, _: Ulid) -> Result<Option<(Handed, bool)>, Self::Error> {
        self.read(None)
    }

    fn entrusted(&self, _: ActorId) -> Result<Vec<ActorId>, Self::Error> {
        self.read(Vec::new())
    }

    fn above(&self, _: Node) -> Result<Vec<Node>, Self::Error> {
        self.read(Vec::new())
    }

    fn below(&self, _: Node) -> Result<Vec<Node>, Self::Error> {
        self.read(Vec::new())
    }
}

/// 同じIDを何度も返す。
struct Repeating(Vec<Ulid>, usize);

impl Ids for Repeating {
    fn next(&mut self) -> Ulid {
        self.1 += 1;
        self.0[self.1 % self.0.len()]
    }
}

fn damage(world: &World, faults: &[Dice]) -> Broken {
    let actors = world.actors.iter().map(|id| Obj::from(*id));
    let objs: Vec<_> = actors
        .chain(world.projects.iter().map(|id| Obj::from(*id)))
        .collect();
    let object = |obj| world.objects[&obj].clone();
    let mut broken = Broken {
        objects: objs.iter().map(|obj| (*obj, object(*obj))).collect(),
        admins: world.admins().unwrap(),
        derived: Vec::new(),
        left: Cell::new(0),
    };
    for fault in faults {
        let at = |die: usize| objs[usize::from(fault[die]) % objs.len()];
        let (one, other) = (at(1), at(2));
        match fault[0] % 9 {
            0 => drop(broken.objects.remove(&one)),
            1 => drop(broken.objects.insert(one, object(other))),
            2 => broken.admins.push(ActorId(other.id)),
            3 => broken.admins.clear(),
            4 => broken.derived.push((one, other)),
            5 => broken.left.set(usize::from(fault[1]) % 12 + 1),
            kind => match broken.objects.get_mut(&one) {
                Some(own) if kind == 6 => *own.rev_mut() = Rev(u32::MAX),
                Some(Object::Project(own)) => {
                    own.now.parent =
                        Some(world.projects[usize::from(fault[2]) % world.projects.len()])
                }
                Some(Object::Actor(own)) => own.now.admin = !own.now.admin,
                _ => {}
            },
        }
    }
    broken
}

/// 起きたことの名前を返す。
fn run(steps: &[Dice], faults: &[Dice], last: &Dice, repeat: bool) -> &'static str {
    let mut world = World::team();
    for dice in steps {
        let (request, op) = read(dice, &world);
        if let Ok(outcome) = world.decide(&request, &op) {
            world.apply(&outcome);
        }
    }
    let (request, op) = read(last, &world);
    let broken = damage(&world, faults);
    // 今ある対象のIDか、二つだけの新しいID
    let used = match last[1] % 2 {
        0 => world.actors.iter().map(|id| id.0).collect(),
        _ => [1, 2].map(Ulid::from_bits).into(),
    };
    let result = match repeat {
        true => decide(&broken, &mut Repeating(used, last[0].into()), &request, &op),
        false => decide(&broken, &mut world.ids, &request, &op),
    };
    match result {
        Ok(_) => "通った",
        Err(Stop::Reject(_)) => "断った",
        Err(Stop::Read(error) | Stop::Broken(error)) => error,
    }
}

proptest! {
    #![proptest_config(config(10_000))]

    #[test]
    fn nothing_given_or_stored_makes_it_panic(
        steps in many(dice(), 0..12),
        faults in many(dice(), 0..8),
        last in dice(),
        repeat: bool,
    ) {
        run(&steps, &faults, &last, repeat);
    }
}

/// 上の試験が空振りでないこと。届き得る止まり方が、すべて起きる。
#[test]
fn every_way_to_stop_happens() {
    let cases = (many(dice(), 12), many(dice(), 3), dice(), any::<bool>());
    let cases = fixed(cases, 6_000).into_iter();
    let seen: BTreeSet<_> = cases
        .map(|(steps, faults, last, repeat)| run(&steps, &faults, &last, repeat))
        .collect();
    let expected = [
        "通った",
        "断った",
        "読めない",
        "名前の文章がない",
        "違う対象が返った",
        "Projectの親子が循環している",
        "更新番号が尽きた",
        "同じIDの文章がある",
        "同じIDの対象がある",
    ];
    assert_eq!(seen, expected.into());
}
