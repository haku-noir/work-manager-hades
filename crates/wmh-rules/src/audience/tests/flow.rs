//! 無作為の操作の列で、値の漏れがないことを確かめる（WMH-26、32、33）。
//!
//! 期待は、つながりの全体を先に求め、相手ごとの可否で計算する。規則の計算は使わない。

use std::{collections::BTreeSet, string::String, vec, vec::Vec};

use proptest::{
    collection::vec as many,
    prelude::*,
    strategy::ValueTree,
    test_runner::{Config, RngAlgorithm, TestRng, TestRunner},
};

use super::*;

const MAX_RECORDS: usize = 7;

/// 番号は、その時にある記録の数で割った余りで選ぶ。
#[derive(Clone, Debug)]
enum Step {
    /// エージェントが記録を書く。指定した値、内容の元、会話の値。
    Write(usize, Vec<usize>, Option<usize>),
    /// 今ある記録に、内容の元を足す。
    AddSource { of: usize, from: usize },
    /// 誰かが厳しくする。
    Tighten { of: usize, by: usize },
    /// 人が値を決める。緩むこともある。
    Person { of: usize, to: usize },
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let (record, audience) = (0..MAX_RECORDS, 0..48usize);
    let write = (
        audience.clone(),
        many(record.clone(), 0..6),
        proptest::option::weighted(0.3, 0..16usize),
    );
    // 多くは、何も制限しない値で書く
    let write = write.prop_map(|(own, from, conversation)| {
        Step::Write(if own < 36 { 47 } else { own }, from, conversation)
    });
    let pair = (record.clone(), record.clone());
    let step = prop_oneof![
        3 => write,
        1 => pair.prop_map(|(of, from)| Step::AddSource { of, from }),
        3 => (record.clone(), audience.clone()).prop_map(|(of, by)| Step::Tighten { of, by }),
        3 => (record, audience).prop_map(|(of, to)| Step::Person { of, to }),
    ];
    many(step, 1..40)
}

/// 確かめる計算。弱めた形に差し替えられる。
#[derive(Clone, Copy)]
struct Rules {
    written: fn(&Audience, &[&Audience], &Conversation) -> Audience,
    spread: fn(&World, usize, &Audience) -> BTreeMap<usize, Audience>,
}

const DESIGN: Rules = Rules {
    written: |own, sources, conversation| {
        written(own, sources.iter().copied(), conversation).unwrap()
    },
    spread: |world, root, after| {
        let derived = |of: &usize| Ok::<_, ()>(world.users(*of));
        let value = |of: &usize| Ok(world.values[*of].clone());
        spread(&root, &world.values[root], after, derived, value).unwrap()
    },
};

#[derive(Default)]
struct World {
    values: Vec<Audience>,
    from: Vec<BTreeSet<usize>>,
    /// 人が緩めた分。その相手に送れなくなるまで残る。
    loosened: BTreeSet<(usize, usize)>,
}

impl World {
    /// `of` を直接元にした記録。
    fn users(&self, of: usize) -> Vec<usize> {
        let users = self.from.iter().enumerate();
        users
            .filter(|(_, from)| from.contains(&of))
            .map(|(at, _)| at)
            .collect()
    }

    /// `below[a][b]` は、b が直接か間接に a を元にしていること。
    fn below(&self) -> Vec<Vec<bool>> {
        let count = self.from.len();
        let mut below = vec![vec![false; count]; count];
        for (user, from) in self.from.iter().enumerate() {
            from.iter().for_each(|source| below[*source][user] = true);
        }
        for via in 0..count {
            for (a, b) in pairs(count, count) {
                below[a][b] |= below[a][via] && below[via][b];
            }
        }
        below
    }

    fn has_cycle(&self) -> bool {
        let below = self.below();
        (0..below.len()).any(|at| below[at][at])
    }

    /// 値を変える。返すのは、あるはずの値。
    fn set(&mut self, of: usize, after: Audience, wanted: Bits, rules: Rules) -> Vec<Bits> {
        let before: Vec<_> = self.values.iter().map(bits).collect();
        let below = self.below();
        let expected = before.iter().enumerate().map(|(at, now)| match at {
            _ if at == of => wanted,
            _ if below[of][at] => close(*now, before[of], wanted),
            _ => *now,
        });
        let expected = expected.collect();
        for (at, value) in (rules.spread)(self, of, &after) {
            self.values[at] = value;
        }
        self.values[of] = after;
        expected
    }

    /// 二つの値の厳しい方にする。
    fn tighten(&mut self, of: usize, by: &Audience, rules: Rules) -> Vec<Bits> {
        let now = &self.values[of];
        let wanted = both(bits(now), bits(by));
        self.set(of, now.strictest(by), wanted, rules)
    }

    /// 一つの操作を行う。返すのは、あるはずの値と、人が値を決めた記録。
    fn take(&mut self, step: &Step, rules: Rules) -> Option<(Vec<Bits>, Option<usize>)> {
        let count = self.values.len();
        let pick = |at: usize| at.checked_rem(count);
        let mut by_person = None;
        let values = match step {
            Step::Write(own, from, conversation) => {
                if count == MAX_RECORDS {
                    return None;
                }
                let from: BTreeSet<_> = from.iter().filter_map(|at| pick(*at)).collect();
                let sources: Vec<_> = from.iter().map(|at| &self.values[*at]).collect();
                let told = conversation.map(|at| &EVERY[32 + at]);
                let limits = sources.iter().copied().chain(told);
                let wanted = limits.fold(bits(&EVERY[*own]), |now, v| both(now, bits(v)));
                let conversation = told.map_or(Conversation::NotGiven, |told| {
                    Conversation::Value(told.ai.clone())
                });
                let value = (rules.written)(&EVERY[*own], &sources, &conversation);
                let mut expected: Vec<_> = self.values.iter().map(bits).collect();
                expected.push(wanted);
                self.values.push(value);
                self.from.push(from);
                expected
            }
            Step::AddSource { of, from } => {
                let (of, from) = (pick(*of)?, pick(*from)?);
                if of == from {
                    return None;
                }
                self.from[of].insert(from);
                self.tighten(of, &self.values[from].clone(), rules)
            }
            Step::Tighten { of, by } => self.tighten(pick(*of)?, &EVERY[*by], rules),
            Step::Person { of, to } => {
                let of = pick(*of)?;
                by_person = Some(of);
                self.set(of, EVERY[*to].clone(), bits(&EVERY[*to]), rules)
            }
        };
        Some((values, by_person))
    }

    /// 一つの操作を行い、あるはずの値と比べる。
    fn check(&mut self, step: &Step, rules: Rules) -> Result<(), String> {
        let before: Vec<_> = self.values.iter().map(bits).collect();
        let Some((expected, by_person)) = self.take(step, rules) else {
            return Ok(());
        };
        let now: Vec<_> = self.values.iter().map(bits).collect();
        for (at, to) in pairs(now.len(), 6) {
            match (now[at][to], expected[at][to]) {
                (true, false) => return Err(format!("漏れ：記録{at}、相手{to}、{step:?}")),
                (false, true) => return Err(format!("余計：記録{at}、相手{to}、{step:?}")),
                (false, false) => _ = self.loosened.remove(&(at, to)),
                (true, true) if before.get(at).is_some_and(|before| !before[to]) => {
                    if by_person != Some(at) {
                        return Err(format!("人のほかが緩めた：記録{at}、相手{to}、{step:?}"));
                    }
                    self.loosened.insert((at, to));
                }
                (true, true) => {}
            }
        }
        for (user, from) in self.from.iter().enumerate() {
            for (source, to) in pairs(now.len(), 6).filter(|(source, _)| from.contains(source)) {
                let looser = now[user][to] && !now[source][to];
                if looser && !self.loosened.contains(&(user, to)) {
                    return Err(format!("元より緩い：記録{user}、相手{to}、{step:?}"));
                }
            }
        }
        Ok(())
    }
}

fn pairs(a: usize, b: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..a).flat_map(move |a| (0..b).map(move |b| (a, b)))
}

fn run(steps: &[Step], rules: Rules) -> Result<World, String> {
    let mut world = World::default();
    for step in steps {
        world.check(step, rules)?;
    }
    Ok(world)
}

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(config(5_000))]

    /// WMH-26、32、33：どの操作の後も、値はあるはずの値と同じで、人が緩めた分を除いて元より緩くない。
    #[test]
    fn nothing_leaks(steps in steps()) {
        run(&steps, DESIGN).map_err(TestCaseError::fail)?;
    }
}

/// いつも同じ操作の列。
fn fixed_steps(count: usize) -> Vec<Vec<Step>> {
    let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
    let mut runner = TestRunner::new_with_rng(config(1), rng);
    let mut one = || steps().new_tree(&mut runner).unwrap().current();
    (0..count).map(|_| one()).collect()
}

/// 間の記録の値の差だけを、順に伝える。先に厳しくなっていた記録で止まる。
fn spread_by_difference(world: &World, root: usize, after: &Audience) -> BTreeMap<usize, Audience> {
    let mut now = world.values.clone();
    let mut todo = vec![(root, after.clone())];
    while let Some((of, after)) = todo.pop() {
        let closed = Audience::newly_closed(&now[of], &after);
        now[of] = after;
        for user in world.users(of) {
            let value = now[user].strictest(&closed);
            if value != now[user] {
                todo.push((user, value));
            }
        }
    }
    now.into_iter().enumerate().collect()
}

/// 直接元にした記録にだけ伝える。
fn spread_one_step(world: &World, root: usize, after: &Audience) -> BTreeMap<usize, Audience> {
    let closed = Audience::newly_closed(&world.values[root], after);
    let users = world.users(root).into_iter();
    users
        .map(|user| (user, world.values[user].strictest(&closed)))
        .collect()
}

/// 名前のあるプロバイダと `external` だけを伝え、一括の値を伝えない。
fn spread_named_only(world: &World, root: usize, after: &Audience) -> BTreeMap<usize, Audience> {
    let mut changed = (DESIGN.spread)(world, root, after);
    for (at, value) in &mut changed {
        let named = PROVIDERS[..3].iter().map(|name| Provider::new(*name));
        let own = named.map(|name| (name.clone(), value.ai.get(&name)));
        value.ai = Ai::new(world.values[*at].ai.all(), own.collect());
    }
    changed
}

/// 本来の形では漏れず、決まりを一つ外した形では漏れが見つかる。
#[test]
fn weakened_rules_leak() {
    let runs = fixed_steps(2_000);
    let cycles = runs.iter().map(|steps| run(steps, DESIGN).unwrap());
    assert!(
        cycles.filter(World::has_cycle).count() > 0,
        "元の関係が輪になる列がない"
    );
    let with_spread = |spread| Rules { spread, ..DESIGN };
    let with_written = |written| Rules { written, ..DESIGN };
    for (name, rules) in [
        ("差だけを順に伝える", with_spread(spread_by_difference)),
        ("一段だけ伝える", with_spread(spread_one_step)),
        ("一括の値を伝えない", with_spread(spread_named_only)),
        (
            "元の値を引き継がない",
            with_written(|own, _, conversation| written(own, [], conversation).unwrap()),
        ),
        (
            "会話の値を引き継がない",
            with_written(|own, sources, _| {
                written(own, sources.iter().copied(), &Conversation::NotGiven).unwrap()
            }),
        ),
    ] {
        let faults = runs.iter().filter_map(|steps| run(steps, rules).err());
        let leaks = faults.filter(|fault| fault.starts_with("漏れ")).count();
        std::println!("{name}: {leaks}/{}", runs.len());
        assert!(leaks > 0, "{name}");
    }
}
