//! 試験の世界を、外のcrateから読み込んで使えること。公開していない名前を使うと、ビルドできない。

#[path = "../src/tests/world.rs"]
mod world;

use proptest::collection::vec as many;
use world::*;

/// 同じ状態に同じ操作を渡せば、答えも、当てた後の状態も同じになる。
#[test]
fn the_same_steps_give_the_same_world() {
    let mut changed = 0;
    for steps in fixed(many(dice(), 20), 100) {
        let [mut one, mut other] = [World::team(), World::team()];
        for dice in &steps {
            let (request, op) = read(dice, &one);
            let decided = one.decide(&request, &op);
            assert_eq!(decided, other.decide(&request, &op));
            if let Ok(outcome) = decided {
                one.apply(&outcome);
                other.apply(&outcome);
                changed += outcome.changes.len();
            }
        }
        assert_eq!(one.objects, other.objects);
        assert_eq!(one.changes, other.changes);
    }
    assert!(changed > 0);
}
