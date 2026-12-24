use std::collections::BTreeSet;

use super::*;

/// 列は一度ずつ載せ、同じ種類の対象の、同じ項目の文章には、同じ決め方だけがある。
#[test]
fn each_kind_of_text_has_one_way() {
    let names: BTreeSet<_> = TEXT_COLUMNS.iter().map(|own| own.column).collect();
    assert_eq!(names.len(), TEXT_COLUMNS.len());
    for of in Kind::ALL {
        for field in Field::ALL {
            let rows = TEXT_COLUMNS.iter().filter(|own| own.needs.is_some());
            let rows = rows.filter(|own| own.of.contains(of) && own.fields.contains(field));
            let ways: Vec<_> = rows.map(|own| own.needs).collect();
            let first = ways.first().copied().flatten();
            assert!(ways.iter().all(|own| *own == first), "{of:?} {field:?}");
            assert_eq!(needs(*of, *field), first);
        }
    }
}
