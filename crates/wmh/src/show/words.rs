//! 語を、全角と半角、大文字と小文字の違いを無視して探す。

use regex::Regex;

use crate::refusal::Refusal;

/// 一度に渡せる語の数と、一つの語の長さ
const MOST_WORDS: usize = 10;
const MOST_LENGTH: usize = 100;
/// 当たった所の前後に示す文字の数
const AROUND: usize = 60;

/// 半角の片仮名と記号。並びは、U+FF61 から U+FF9F までの、全角の字
const HALF: &str = "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテト\
                    ナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜";
/// 濁点か半濁点を付けられる字と、付けた字
const VOICED: [(&str, &str, char); 2] = [
    (
        "ウカキクケコサシスセソタチツテトハヒフヘホ",
        "ヴガギグゲゴザジズゼゾダヂヅデドバビブベボ",
        'ﾞ',
    ),
    ("ハヒフヘホ", "パピプペポ", 'ﾟ'),
];

/// 探す語のすべて
pub struct Words(Vec<Regex>);

impl Words {
    /// 空白で区切った語。全角の空白でも区切る
    pub fn parse(text: &str) -> Result<Self, Refusal> {
        let folded = folded(text);
        let words: Vec<&str> = folded.split_whitespace().collect();
        let fits = |own: &&str| own.chars().count() <= MOST_LENGTH;
        if words.is_empty() || words.len() > MOST_WORDS || !words.iter().all(fits) {
            let message = format!("探す語は、{MOST_WORDS}個まで、一つ{MOST_LENGTH}字までで渡す");
            return Err(Refusal::invalid(message));
        }
        let words = words.into_iter().map(|own| {
            let pattern: String = own.chars().map(pattern).collect();
            Regex::new(&pattern)
                .map_err(|_| Refusal::new("internal", "探す語を、探せる形にできない"))
        });
        Ok(Self(words.collect::<Result<_, _>>()?))
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// 文章に含まれる語の番号
    pub fn within<'a>(&'a self, text: &'a str) -> impl Iterator<Item = usize> + 'a {
        let all = self.0.iter().enumerate();
        all.filter(|(_, word)| word.is_match(text)).map(|own| own.0)
    }

    /// 初めに当たった所の行。長ければ、前後だけを残す
    pub fn excerpt(&self, text: &str) -> String {
        let found = self.0.iter().filter_map(|word| word.find(text));
        let Some(found) = found.min_by_key(|own| own.start()) else {
            return String::new();
        };
        let from = text[..found.start()].rfind('\n').map_or(0, |at| at + 1);
        let to = text[found.end()..].find('\n');
        let to = to.map_or(text.len(), |at| found.end() + at);
        let before: Vec<char> = text[from..found.start()].chars().collect();
        let after: Vec<char> = text[found.end()..to].chars().collect();
        let mut out = String::new();
        if before.len() > AROUND {
            out.push('…');
        }
        out.extend(&before[before.len().saturating_sub(AROUND)..]);
        out.push_str(found.as_str());
        out.extend(after.iter().take(AROUND));
        if after.len() > AROUND {
            out.push('…');
        }
        out.trim().into()
    }
}

/// 違いを無視する字を、一つの字にそろえる。全角の英数字と記号は半角に、大文字は小文字に、半角の片仮名は
/// 全角にする
fn folded(text: &str) -> String {
    let mut out = String::new();
    for own in text.chars() {
        let voiced = VOICED.iter().find(|(_, _, mark)| *mark == own);
        if let Some((plain, marked, _)) = voiced
            && let Some(last) = out.chars().last()
            && let Some(at) = plain.chars().position(|own| own == last)
        {
            out.pop();
            out.extend(marked.chars().nth(at));
            continue;
        }
        match own {
            '\u{3000}' => out.push(' '),
            '！'..='～' => out.extend(moved(own, 0xff01, 0x21).map(small)),
            '｡'..='ﾟ' => out.extend(HALF.chars().nth(own as usize - 0xff61)),
            _ => out.push(small(own)),
        }
    }
    out
}

fn moved(own: char, from: u32, to: u32) -> Option<char> {
    char::from_u32(own as u32 - from + to)
}

/// 小文字。一つの字にならなければ、そのまま
fn small(own: char) -> char {
    let mut all = own.to_lowercase();
    match (all.next(), all.next()) {
        (Some(one), None) => one,
        _ => own,
    }
}

/// そろえた字の、元の字のどれにも当たる形
fn pattern(own: char) -> String {
    let mut all = vec![own.to_string()];
    let mut upper = own.to_uppercase();
    if let (Some(one), None) = (upper.next(), upper.next())
        && small(one) == own
        && one != own
    {
        all.push(one.to_string());
    }
    for one in all.clone() {
        let wide = one.chars().next().filter(|own| ('!'..='~').contains(own));
        all.extend(
            wide.and_then(|own| moved(own, 0x21, 0xff01))
                .map(String::from),
        );
    }
    let half = |own: char| {
        let at = HALF.chars().position(|half| half == own)?;
        char::from_u32(0xff61 + at as u32)
    };
    all.extend(half(own).map(String::from));
    for (plain, marked, mark) in VOICED {
        let at = marked.chars().position(|marked| marked == own);
        let plain = at.and_then(|at| plain.chars().nth(at));
        if let Some(half) = plain.and_then(half) {
            all.push(format!("{half}{mark}"));
        }
    }
    let all: Vec<String> = all.iter().map(|own| regex::escape(own)).collect();
    match all.as_slice() {
        [one] => one.clone(),
        all => format!("(?:{})", all.join("|")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(words: &str, text: &str) -> bool {
        let words = Words::parse(words).unwrap();
        words.within(text).count() == words.count()
    }

    /// 全角と半角、大文字と小文字の違いを、語と文章のどちらにあっても無視する
    #[test]
    fn width_and_case_do_not_matter() {
        for all in [
            &["api", "API", "ａｐｉ", "ＡＰＩ", "Aｐi"][..],
            &["ガギグ", "ｶﾞｷﾞｸﾞ", "ガｷﾞグ"],
            &["パン", "ﾊﾟﾝ"],
            &["ヴァー", "ｳﾞｧｰ"],
            &["「a・b」。", "｢A･B｣｡"],
            &["1-(2)", "１－（２）", "１-(２）"],
            &["é", "É"],
        ] {
            for (one, other) in all
                .iter()
                .flat_map(|one| all.iter().map(move |own| (one, own)))
            {
                assert!(hits(one, &format!("前{other}後")), "{one} {other}");
            }
        }
        assert!(!hits("カキ", "ガギ") && !hits("ガ", "ｶ") && !hits("ハ", "ほ"));
        // 正規表現の記号は、そのままの字として探す
        assert!(!hits("a.c", "abc") && hits("a.c", "a.c") && hits("撮影", "撮影日"));
    }

    #[test]
    fn words_are_split_by_spaces() {
        assert!(hits("撮影　日付", "日付は撮影のとき"));
        assert!(!hits("撮影 更新", "日付は撮影のとき"));
        for bad in ["", " 　", &"字".repeat(101), &"字 ".repeat(11)] {
            assert!(Words::parse(bad).is_err());
        }
    }

    /// 当たった行だけを、前後の字を限って示す
    #[test]
    fn excerpts_are_short() {
        let words = Words::parse("当たり 後").unwrap();
        assert_eq!(
            words.excerpt("前の行\n  ここが当たり。\n後の行"),
            "ここが当たり。"
        );
        let text = format!("{}当たり{}", "あ".repeat(61), "い".repeat(60));
        let expected = format!("…{}当たり{}", "あ".repeat(60), "い".repeat(60));
        assert_eq!(words.excerpt(&text), expected);
        let text = format!("{}当たり{}", "あ".repeat(60), "い".repeat(61));
        assert!(words.excerpt(&text).ends_with("い…") && words.excerpt(&text).starts_with('あ'));
    }
}
