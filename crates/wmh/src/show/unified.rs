//! 二つの文章の、行ごとの差分。

/// 探す違いの上限。超えたら、違う所の全体を、一つの違いとして示す
const MOST: usize = 1000;

/// `diff -U0` の形の差分。前後の行は付けない。同じなら空
pub fn unified(before: &str, after: &str) -> String {
    let old: Vec<&str> = before.split_inclusive('\n').collect();
    let new: Vec<&str> = after.split_inclusive('\n').collect();
    let mut out = String::new();
    for (from, to) in changes(&old, &new) {
        out += &format!("@@ -{} +{} @@\n", place(&from), place(&to));
        for (sign, all, at) in [('-', &old, from), ('+', &new, to)] {
            for line in &all[at] {
                out.push(sign);
                out += line;
                if !line.ends_with('\n') {
                    out += "\n\\ No newline at end of file\n";
                }
            }
        }
    }
    out
}

type Lines = std::ops::Range<usize>;

/// 行の範囲。1行なら数だけ、0行なら、直前の行の番号と0
fn place(at: &Lines) -> String {
    match at.len() {
        0 => format!("{},0", at.start),
        1 => format!("{}", at.start + 1),
        count => format!("{},{count}", at.start + 1),
    }
}

/// 違う所の、前と後の範囲。初めと終わりの同じ行を除き、残りを、最も少ない違いで合わせる
fn changes(old: &[&str], new: &[&str]) -> Vec<(Lines, Lines)> {
    let same = |all: &mut dyn Iterator<Item = (&&str, &&str)>| {
        all.take_while(|own| own.0 == own.1).count()
    };
    let head = same(&mut old.iter().zip(new));
    let tail = same(&mut old[head..].iter().rev().zip(new[head..].iter().rev()));
    let (old, new) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let mut all: Vec<(Lines, Lines)> = Vec::new();
    let (mut from, mut to) = (0, 0);
    let ends = (old.len(), new.len());
    for (one, other) in matches(old, new).into_iter().chain([ends]) {
        if from < one || to < other {
            all.push((head + from..head + one, head + to..head + other));
        }
        (from, to) = (one + 1, other + 1);
    }
    all
}

/// 同じとみなす行の組。Myersの方法で、違いの少ない順に進める
fn matches(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let most = (old.len() + new.len()).min(MOST);
    let middle = most + 1;
    // `reach[middle + k]` は、`前の位置 - 後の位置 = k` の線で、着いた前の位置
    let mut reach = vec![0_usize; 2 * middle + 1];
    let mut steps = Vec::new();
    for count in 0..=most {
        steps.push(reach[middle - count..=middle + count].to_vec());
        for turn in 0..=count {
            let line = middle + 2 * turn - count;
            let down = turn == 0 || (turn != count && reach[line - 1] < reach[line + 1]);
            let mut from = if down {
                reach[line + 1]
            } else {
                reach[line - 1] + 1
            };
            // 後の位置が負になる線は、まだ着けない
            let Some(mut to) = (from + middle).checked_sub(line) else {
                continue;
            };
            while from < old.len() && to < new.len() && old[from] == new[to] {
                (from, to) = (from + 1, to + 1);
            }
            reach[line] = from;
            if from >= old.len() && to >= new.len() {
                return back(steps, old.len(), new.len());
            }
        }
    }
    Vec::new()
}

/// 着いた道を、後ろからたどる
fn back(steps: Vec<Vec<usize>>, from: usize, to: usize) -> Vec<(usize, usize)> {
    let (mut from, mut to) = (from as isize, to as isize);
    let mut all = Vec::new();
    for (count, reach) in steps.iter().enumerate().rev() {
        let (count, line) = (count as isize, from - to);
        // `reach` は、線 `-count` から `count` までの、一つ前までの位置
        let at = |line: isize| reach[(line + count) as usize] as isize;
        let down = line == -count || (line != count && at(line - 1) < at(line + 1));
        let start = match count {
            0 => 0,
            _ if down => at(line + 1),
            _ => at(line - 1) + 1,
        };
        while from > start {
            (from, to) = (from - 1, to - 1);
            all.push((from as usize, to as usize));
        }
        (from, to) = if down { (from, to - 1) } else { (from - 1, to) };
    }
    all.reverse();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changed_lines_are_shown() {
        for (before, after, expected) in [
            ("a\nb\n", "a\nb\n", ""),
            ("a\nb\nc\n", "a\nx\nc\n", "@@ -2 +2 @@\n-b\n+x\n"),
            ("a\nc\n", "a\nb\nc\n", "@@ -1,0 +2 @@\n+b\n"),
            ("a\nb\nc\n", "c\n", "@@ -1,2 +0,0 @@\n-a\n-b\n"),
            ("", "a\nb\n", "@@ -0,0 +1,2 @@\n+a\n+b\n"),
            (
                "a",
                "a\n",
                "@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+a\n",
            ),
            (
                "a\nb\nc\nd\n",
                "b\nc\nx\nd\n",
                "@@ -1 +0,0 @@\n-a\n@@ -3,0 +3 @@\n+x\n",
            ),
        ] {
            assert_eq!(unified(before, after), expected, "{before:?} {after:?}");
        }
    }

    /// 示した違いを当てると、後の文章になる。違いの数は、総当たりで求めた最も少ない数と同じ
    #[test]
    fn changes_turn_one_into_the_other() {
        let mut dice = 1_u32;
        let mut roll = |sides: u32| {
            dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (dice >> 16) % sides
        };
        for _ in 0..500 {
            let mut lines = || -> Vec<&str> {
                let count = roll(9);
                (0..count)
                    .map(|_| ["a\n", "b\n", "c\n"][roll(3) as usize])
                    .collect()
            };
            let (old, new) = (lines(), lines());
            let (mut made, mut at, mut count) = (Vec::<&str>::new(), 0, 0);
            for (from, to) in changes(&old, &new) {
                made.extend(&old[at..from.start]);
                made.extend(&new[to.clone()]);
                at = from.end;
                count += from.len() + to.len();
            }
            made.extend(&old[at..]);
            assert_eq!(made, new);
            let mut table = vec![vec![0; new.len() + 1]; old.len() + 1];
            for (from, one) in old.iter().enumerate() {
                for (to, other) in new.iter().enumerate() {
                    table[from + 1][to + 1] = match one == other {
                        true => table[from][to] + 1,
                        false => table[from][to + 1].max(table[from + 1][to]),
                    };
                }
            }
            let same: usize = table[old.len()][new.len()];
            assert_eq!(count, old.len() + new.len() - 2 * same, "{old:?} {new:?}");
        }
    }

    /// 違いが多すぎるときは、細かく合わせずに、全体を入れ替えたものとして示す
    #[test]
    fn too_many_changes_become_one() {
        let lines = |name: &str| {
            (0..2000)
                .map(|at| format!("{name}{at}\n"))
                .collect::<String>()
        };
        let own = unified(
            &format!("初め\n{}", lines("a")),
            &format!("初め\n{}", lines("b")),
        );
        assert!(own.starts_with("@@ -2,2000 +2,2000 @@\n-a0\n"));
        assert_eq!(own.matches("@@ -").count(), 1);
    }
}
