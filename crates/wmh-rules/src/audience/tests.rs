//! 値の計算を、共通の試験データと、すべての組み合わせで確かめる。
//!
//! 期待は、値を相手ごとの可否に開いて求める。規則の計算は使わない。

use std::{collections::BTreeMap, format, string::String, sync::LazyLock, vec::Vec};

use serde_json::Value;

use super::*;

mod flow;

/// 3製品に共通の試験データ。
const SHARED_CASES: &str = include_str!("../../../../contracts/kbp-io/visibility-cases.json");

/// 最後の一つは、値の例外に名前が出ないプロバイダ。
const PROVIDERS: [&str; 4] = ["claude", "codex", "agy", "newcomer"];

/// 送れるか。プロバイダの4つと、`external` の限られた相手、すべての相手。
type Bits = [bool; 6];

fn provider(name: &str) -> Provider {
    Provider::parse(name).unwrap()
}

fn allows(ai: &Ai, provider: &str) -> bool {
    let own = ai.exceptions().find(|(name, _)| name.as_str() == provider);
    own.map_or(ai.all(), |(_, own)| own) == Permission::Allow
}

fn bits(value: &Audience) -> Bits {
    let [claude, codex, agy, newcomer] = PROVIDERS.map(|name| allows(&value.ai, name));
    let limited = value.external != External::None;
    let public = value.external == External::Public;
    [claude, codex, agy, newcomer, limited, public]
}

fn zip(a: Bits, b: Bits, pick: fn(bool, bool) -> bool) -> Bits {
    std::array::from_fn(|at| pick(a[at], b[at]))
}

fn both(a: Bits, b: Bits) -> Bits {
    zip(a, b, |a, b| a && b)
}

/// `before` から `after` で新しく送れなくなった相手を、`now` から外す。
/// 限られた相手に出せなければ、すべての相手にも出せない。
fn close(now: Bits, before: Bits, after: Bits) -> Bits {
    let new = zip(before, after, |before, after| before && !after);
    let mut now = zip(now, new, |now, new| now && !new);
    now[5] &= now[4];
    now
}

/// 可否から値を作る。名前のないプロバイダの可否を、一括の値にする。
fn value(bits: Bits) -> Audience {
    let permission = |allow| match allow {
        true => Permission::Allow,
        false => Permission::Deny,
    };
    let named = PROVIDERS[..3].iter().zip(bits);
    let named = named.map(|(name, allow)| (provider(name), permission(allow)));
    Audience {
        ai: Ai::new(permission(bits[3]), named.collect()),
        external: match (bits[4], bits[5]) {
            (_, true) => External::Public,
            (true, false) => External::Limited,
            (false, false) => External::None,
        },
    }
}

/// 3つのプロバイダと一括の値、`external` のすべての組み合わせ（48通り）。
static EVERY: LazyLock<Vec<Audience>> = LazyLock::new(|| {
    let one = |at: usize| {
        let ai = [1, 2, 4, 8].map(|bit| at & bit != 0);
        value([ai[0], ai[1], ai[2], ai[3], at >= 16, at >= 32])
    };
    (0..48).map(one).collect()
});

/// `root` を `before` から `after` に変えたとき、それを元にした記録の、変わった値。
fn spread_from<K: Ord + Clone, E>(
    root: &K,
    before: &Audience,
    after: &Audience,
    derived: impl FnMut(&K) -> Result<Vec<K>, E>,
    value: impl FnMut(&K) -> Result<Audience, E>,
) -> Result<BTreeMap<K, Audience>, E> {
    let closed = Audience::newly_closed(before, after);
    let (close, mut value) = (|own: &Audience| own.strictest(&closed), value);
    let mut changed = spread([root.clone()], close, derived, |of| value(of).map(Some))?;
    changed.remove(root);
    Ok(changed)
}

// ---- 共通の試験データ ----

fn cases(group: &str, count: usize) -> Vec<Value> {
    let all: Value = serde_json::from_str(SHARED_CASES).unwrap();
    let cases = all[group].as_array().unwrap().clone();
    assert_eq!(cases.len(), count, "{group}");
    cases
}

fn ai(value: &Value) -> Ai {
    let permission = |value: &Value| match value.as_str() {
        Some("allow") => Permission::Allow,
        Some("deny") => Permission::Deny,
        _ => panic!("{value}"),
    };
    let except = value["except"].as_object().unwrap();
    let except = except
        .iter()
        .map(|(name, own)| (provider(name), permission(own)));
    Ai::new(permission(&value["all"]), except.collect())
}

fn audience(value: &Value) -> Audience {
    Audience {
        ai: ai(value),
        external: External::Limited,
    }
}

fn list(value: &Value, one: fn(&Value) -> Audience) -> Vec<Audience> {
    value.as_array().unwrap().iter().map(one).collect()
}

/// WMH-26：二つの値を合わせる。
#[test]
fn shared_combine() {
    for case in cases("combine", 136) {
        let values = list(&case["in"], audience);
        let [a, b] = values.as_slice() else {
            panic!("{case}")
        };
        assert_eq!(a.strictest(b), audience(&case["out"]), "{case}");
    }
}

/// WMH-17：読む相手に送れるか。
#[test]
fn shared_readable() {
    for case in cases("readable", 112) {
        let reader = match case["for"].as_str().unwrap() {
            "human" => Reader::Human,
            "index" => Reader::Index,
            "ai" => Reader::AnyAi,
            named => Reader::Ai(provider(named.strip_prefix("ai:").unwrap())),
        };
        let value = audience(&case["value"]);
        assert_eq!(Value::from(value.readable(&reader)), case["out"], "{case}");
    }
}

/// WMH-32：元で新しく送れなくなった分だけを、送れなくする。
#[test]
fn shared_tighten() {
    for case in cases("tighten", 120) {
        let closed = Audience::newly_closed(&audience(&case["before"]), &audience(&case["after"]));
        let value = audience(&case["value"]).strictest(&closed);
        assert_eq!(value, audience(&case["out"]), "{case}");
    }
}

/// WMH-32：元にした記録へ、順に伝わる。
#[test]
fn shared_propagate() {
    for case in cases("propagate", 7) {
        let read = |value: &Value| -> BTreeMap<String, Audience> {
            let values = value.as_object().unwrap().iter();
            values.map(|(k, v)| (k.clone(), audience(v))).collect()
        };
        let mut now = read(&case["start"]);
        let from = case["from"].as_object().unwrap();
        let steps = case["steps"].as_array().unwrap();
        let after = case["after"].as_array().unwrap();
        assert_eq!(steps.len(), after.len(), "{case}");
        for (step, after) in steps.iter().zip(after) {
            let root = String::from(step["of"].as_str().unwrap());
            let to = audience(&step["value"]);
            let derived = |of: &String| {
                let of = Value::from(of.as_str());
                let users = from
                    .iter()
                    .filter(|(_, sources)| sources.as_array().unwrap().contains(&of));
                Ok::<_, ()>(users.map(|(name, _)| name.clone()).collect())
            };
            let changed = spread_from(&root, &now[&root], &to, derived, |k| Ok(now[k].clone()));
            now.extend(changed.unwrap());
            now.insert(root, to);
            assert_eq!(now, read(after), "{step} {case}");
        }
    }
}

/// WMH-33：会話の値と、元にしたものの値を引き継ぐ。
#[test]
fn shared_session() {
    for case in cases("session", 6) {
        let lines = case["lines"].as_array().unwrap();
        let conversation = match lines.is_empty() {
            true => Conversation::NotGiven,
            false => Conversation::from_lines(lines.iter().map(|line| Some(ai(&line["ai"])))),
        };
        let sources = list(&case["from"], audience);
        let value = written(&audience(&case["own"]), &sources, &conversation);
        assert_eq!(value, Some(audience(&case["out"])), "{case}");
    }
}

/// WMH-26、32：元の値が前より緩く戻っても、知っている厳しい値を保つ。
#[test]
fn shared_resync() {
    for case in cases("resync", 4) {
        let known = audience(&case["known"]);
        let keep = known.strictest(&audience(&case["now"]));
        assert_eq!(keep, audience(&case["keep"]), "{case}");
        let derived = audience(&case["derived_before"]);
        let derived = derived.strictest(&Audience::newly_closed(&known, &keep));
        assert_eq!(derived, audience(&case["derived_after"]), "{case}");
    }
}

// ---- すべての組み合わせ ----

/// WMH-26：同じ意味の値は等しく、書いた値をそのまま取り出せる。
#[test]
fn every_value_has_one_form() {
    let values = &*EVERY;
    for (at, a) in values.iter().enumerate() {
        assert_eq!(value(bits(a)), *a);
        let again = a.ai.exceptions().map(|(name, own)| (name.clone(), own));
        assert_eq!(Ai::new(a.ai.all(), again.collect()), a.ai);
        assert!(values[..at].iter().all(|b| bits(a) != bits(b) && a != b));
    }
}

/// WMH-26：合わせた値は、二つの両方が許す相手だけを許す。
#[test]
fn every_pair_combines_to_the_strictest() {
    for a in EVERY.iter() {
        for b in EVERY.iter() {
            let expected = value(both(bits(a), bits(b)));
            assert_eq!(a.strictest(b), expected, "{a:?} {b:?}");
        }
    }
}

/// WMH-32：新しく送れなくなった相手だけを外し、ほかの相手は変えない。
#[test]
fn every_change_closes_only_what_is_new() {
    let values: Vec<_> = EVERY.iter().map(|v| (bits(v), v)).collect();
    for (before, a) in &values {
        for (after, b) in &values {
            let closed = Audience::newly_closed(a, b);
            for (now, target) in &values {
                let expected = close(*now, *before, *after);
                let got = bits(&target.strictest(&closed));
                assert_eq!(got, expected, "{a:?} {b:?} {target:?}");
            }
        }
    }
}

/// WMH-26：新しく送れるようになった相手だけを足し、ほかの相手は変えない。
#[test]
fn every_change_opens_only_what_is_new() {
    let values: Vec<_> = EVERY.iter().map(|v| (bits(v), v)).collect();
    for (before, a) in &values {
        for (after, b) in &values {
            let opened = Audience::newly_opened(a, b);
            let new = zip(*before, *after, |before, after| !before && after);
            for (now, target) in &values {
                let mut expected = zip(*now, new, |now, new| now || new);
                // すべての相手に出せるなら、限られた相手にも出せる
                expected[4] |= expected[5];
                let got = bits(&target.loosest(&opened));
                assert_eq!(got, expected, "{a:?} {b:?} {target:?}");
            }
        }
    }
}

/// WMH-39：分けたものを返さなければ、会話の値は厳しくならず、分けなかったものを返しても
/// 厳しくならない。
#[test]
fn wmh_39_lists_do_not_narrow_the_conversation() {
    let all = |bits: Bits| [bits[0], bits[1], bits[2], bits[3]];
    let ai = Reader::Ai(provider("claude"));
    for own in EVERY.iter() {
        for told in EVERY.iter().filter(|v| v.external == External::Public) {
            let (now, conversation) = (all(bits(told)), Conversation::Value(told.ai.clone()));
            let after = all(both(bits(told), bits(own)));
            for reader in [&ai, &Reader::AnyAi] {
                assert_eq!(own.set_apart(reader, &conversation), after != now);
            }
            for reader in [Reader::Human, Reader::Index] {
                assert!(!own.set_apart(&reader, &conversation));
            }
        }
        // 読めなければ制限のあるものをすべて分け、指定がなければ分けない
        let limited = all(bits(own)).contains(&false);
        assert_eq!(own.set_apart(&ai, &Conversation::Unreadable), limited);
        assert!(!own.set_apart(&ai, &Conversation::NotGiven));
        assert!(!own.set_apart(&Reader::Human, &Conversation::Unreadable));
    }
}

/// WMH-17：読む相手のすべての種類。`external` は、読めるかに関わらない。
#[test]
fn every_value_and_reader() {
    for a in EVERY.iter() {
        let ai = &bits(a)[..4];
        assert!(a.readable(&Reader::Human));
        assert_eq!(a.readable(&Reader::Index), ai.contains(&true), "{a:?}");
        assert_eq!(a.readable(&Reader::AnyAi), !ai.contains(&false), "{a:?}");
        for (name, allow) in PROVIDERS.iter().zip(ai) {
            let reader = Reader::Ai(provider(name));
            assert_eq!(a.readable(&reader), *allow, "{a:?} {name}");
        }
    }
}

/// WMH-17：索引に返す1件には、付けた値で後から誰に絞っても、その相手に送れるものだけが入る。`external` も同じ。
#[test]
fn wmh_17_what_is_within_an_item_goes_wherever_the_item_goes() {
    for item in EVERY.iter() {
        let reader = Reader::Index.within(item);
        for own in EVERY.iter() {
            let covered = both(bits(item), bits(own)) == bits(item);
            let some = bits(own)[..4].contains(&true);
            assert_eq!(own.readable(&reader), covered && some, "{item:?} {own:?}");
        }
        // 索引のほかの相手では、変わらない。入れ子では、内側の値に替わる
        for reader in [Reader::Human, Reader::AnyAi, Reader::Ai(provider("claude"))] {
            assert_eq!(reader.within(item), reader);
        }
        assert_eq!(reader.within(&EVERY[0]), Reader::Index.within(&EVERY[0]));
    }
}

/// WMH-26、33：指定した値、元の値、会話の値のどれよりも緩くならない。会話の値は `external` を変えない。
#[test]
fn every_written_value_keeps_all_limits() {
    for own in EVERY.iter() {
        for source in EVERY.iter() {
            let plain = both(bits(own), bits(source));
            let result = written(own, [source], &Conversation::NotGiven);
            assert_eq!(result, Some(value(plain)));
            for told in EVERY.iter().filter(|v| v.external == External::Public) {
                let expected = Some(value(both(plain, bits(told))));
                let conversation = Conversation::Value(told.ai.clone());
                let result = written(own, [source], &conversation);
                assert_eq!(result, expected, "{own:?} {source:?} {conversation:?}");
            }
        }
    }
}

/// WMH-33：会話の値が読めなければ、書くものの値を決めない。
#[test]
fn an_unreadable_conversation_gives_no_value() {
    assert_eq!(Conversation::from_lines([]), Conversation::Unreadable);
    for own in EVERY.iter() {
        assert_eq!(written(own, [], &Conversation::Unreadable), None);
    }
}

/// 名前は、文章を書けない形に限る。外れた名前を含む行は、会話の値を読めないものにする。
#[test]
fn provider_names_are_plain() {
    let long = "a".repeat(33);
    for name in ["claude", "gpt-5_x", "0", &long[1..]] {
        assert_eq!(Provider::parse(name).unwrap().as_str(), name);
    }
    for name in ["", &long, "Claude", "a b", "a.b", "a\n", "あ", "a/b"] {
        assert_eq!(Provider::parse(name), None, "{name}");
    }
    let good = Some(except(Permission::Allow, &["codex"]));
    for lines in [[good.clone(), None], [None, good]] {
        assert_eq!(Conversation::from_lines(lines), Conversation::Unreadable);
    }
}

// ---- 数が多いとき、返すものの過不足 ----

/// 名前の付いたプロバイダだけを、一括と違う値にする。
fn except(all: Permission, names: &[&str]) -> Ai {
    let own = names.iter().map(|name| (provider(name), all.opposite()));
    Ai::new(all, own.collect())
}

/// WMH-17、26：例外がいくつあっても、最後の一つまで効き、ほかの相手は一括の値になる。
#[test]
fn every_exception_counts() {
    let names = ["a", "b", "c", "d", "e"];
    for all in [Permission::Allow, Permission::Deny] {
        let value = Audience {
            ai: except(all, &names),
            external: External::Public,
        };
        assert_eq!(value.ai.exceptions().count(), names.len());
        for name in names {
            let reader = Reader::Ai(provider(name));
            assert_eq!(value.readable(&reader), all == Permission::Deny, "{name}");
        }
        let other = Reader::Ai(provider("other"));
        assert_eq!(value.readable(&other), all == Permission::Allow);
    }
}

/// WMH-33：会話の値は、どの行の制限も残す。行の順番によらない。
#[test]
fn every_line_of_the_conversation_counts() {
    let expected = Conversation::Value(except(Permission::Allow, &["p", "q", "r"]));
    let lines = [&["p"][..], &["q"], &["r"], &[]].map(|names| except(Permission::Allow, names));
    for first in 0..lines.len() {
        let mut turned = lines.clone();
        turned.rotate_left(first);
        assert_eq!(Conversation::from_lines(turned.clone().map(Some)), expected);
        turned.reverse();
        assert_eq!(Conversation::from_lines(turned.map(Some)), expected);
    }
}

/// WMH-26：元がいくつあっても、どの元の制限も残す。
#[test]
fn every_source_counts() {
    let open = value([true; 6]);
    let limited = Audience {
        ai: except(Permission::Allow, &["p"]),
        external: External::None,
    };
    for at in 0..5 {
        let mut sources = std::vec![open.clone(); 5];
        sources[at] = limited.clone();
        let result = written(&open, &sources, &Conversation::NotGiven);
        assert_eq!(result, Some(limited.clone()), "{at}");
    }
}

/// `from` は（元にした記録、元）の組。0番を、すべて可からすべて不可にしたときに返るもの。
fn changed_by_closing(from: &[(usize, usize)], now: &[Bits]) -> BTreeMap<usize, Audience> {
    let derived = |of: &usize| {
        let users = from.iter().filter(|(_, source)| source == of);
        Ok::<_, ()>(users.map(|(user, _)| *user).collect())
    };
    let (open, shut) = (value([true; 6]), value([false; 6]));
    spread_from(&0, &open, &shut, derived, |at| Ok(value(now[*at]))).unwrap()
}

/// WMH-32：先に厳しくなっていた記録の先まで伝え、値が変わった記録だけを返す。
#[test]
fn only_changed_records_are_returned() {
    let now = [[true; 6], [false; 6], [true; 6]];
    let changed = changed_by_closing(&[(1, 0), (2, 1)], &now);
    assert_eq!(changed, BTreeMap::from([(2, value([false; 6]))]));
}

/// WMH-32：元の関係が輪になっていても、変えた記録そのものは返さない。
#[test]
fn a_cycle_does_not_return_the_root() {
    let changed = changed_by_closing(&[(1, 0), (0, 1)], &[[true; 6]; 2]);
    assert_eq!(changed, BTreeMap::from([(1, value([false; 6]))]));
}

/// 読み出しに失敗したら、伝わる先を一部だけ返さずに、失敗を返す。
#[test]
fn a_failed_read_stops_the_spread() {
    let (open, shut) = (value([true; 6]), value([false; 6]));
    let derived = |of: &i32| match *of {
        0 => Ok(std::vec![1, 2]),
        _ => Err(format!("derived {of}")),
    };
    assert!(spread_from(&0, &open, &shut, derived, |_| Ok(open.clone())).is_err());
    let one = |of: &i32| Ok(if *of == 0 { std::vec![1] } else { Vec::new() });
    assert_eq!(
        spread_from(&0, &open, &shut, one, |_| Err("value")),
        Err("value")
    );
}
