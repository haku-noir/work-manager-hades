//! 今の時刻と、新しいID。

use std::time::{SystemTime, UNIX_EPOCH};

use wmh_rules::Ids;
use wmh_rules::ids::{Time, Ulid};

use crate::refusal::Refusal;

pub fn now() -> Time {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    Time(now.map_or(0, |now| now.as_millis() as u64))
}

/// ULIDを、時刻と乱数から作る。一つの操作の中では、作った順に大きくなる
pub struct NewIds(u128);

impl NewIds {
    pub fn new(at: Time) -> Result<Self, Refusal> {
        let mut random = [0; 16];
        getrandom::fill(&mut random)
            .map_err(|_| Refusal::new("internal", "OSから乱数を得られない"))?;
        // 乱数の一番上のビットは0にする。続けて1ずつ増やしても、時刻の側にあふれない
        let random = u128::from_be_bytes(random) >> 49;
        Ok(Self(u128::from(at.0 & 0xffff_ffff_ffff) << 80 | random))
    }
}

impl Ids for NewIds {
    fn next(&mut self) -> Ulid {
        self.0 += 1;
        Ulid::from_bits(self.0)
    }
}

/// UTCのRFC 3339形式。ミリ秒まで書く
pub fn rfc3339(at: Time) -> String {
    let (seconds, millis) = (at.0 / 1000, at.0 % 1000);
    let (days, rest) = (seconds / 86400, seconds % 86400);
    // 3月1日から始まる年で数えると、うるう日が年の最後に来る
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = era * 400 + year + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_in_utc() {
        for (at, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (1_901_264_400_007, "2030-04-01T09:00:00.007Z"),
            (4_107_542_399_999, "2100-02-28T23:59:59.999Z"),
            (4_107_542_400_000, "2100-03-01T00:00:00.000Z"),
        ] {
            assert_eq!(rfc3339(Time(at)), text);
        }
    }

    #[test]
    fn ids_grow_and_carry_the_time() {
        let mut ids = NewIds::new(Time(1_901_264_400_000)).unwrap();
        let (one, two) = (ids.next(), ids.next());
        assert!(one < two);
        assert_eq!(two.bits() >> 80, 1_901_264_400_000);
        assert_ne!(
            NewIds::new(Time(0)).unwrap().next(),
            NewIds::new(Time(0)).unwrap().next()
        );
    }
}
