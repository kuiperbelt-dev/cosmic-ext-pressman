//! Merge and undo cases where a wrong answer loses or invents an edit, each with the smallest input that shows it.
mod common;
use common::cards::*;
use contacts_core::*;

fn saved_and_undone(
    original: &str,
    change: impl Fn(&mut Form),
    theirs_after: impl Fn(&Card) -> Card,
) -> (Card, Merged) {
    let o = c3(original);
    let mut e = Edit::begin(&o, &NoPhotos);
    change(&mut e.form);
    let saved = e.card();
    let current = theirs_after(&saved);
    let m = e.undo(&saved, &NoPhotos).against(&current, &NoPhotos);
    (current, m)
}

/// Two numbers deleted and one added: nothing says the new one is an edit of either, so undo does not turn it into one.
#[test]
fn undo_does_not_pair_entries_when_the_counts_differ() {
    let (current, m) = saved_and_undone(
        "TEL;TYPE=HOME;X-P=1:111\r\nTEL;TYPE=WORK;X-P=2:222\r\n",
        |f| {
            f.phones.clear();
            f.phones
                .push(Item::new("999".into(), Label::known("mobile")));
        },
        |s| s.clone(),
    );
    assert!(m.is_clean(), "{:?}", m.clashes);
    let r = text(&m.apply(&current));
    assert!(r.contains("X-P=1") && r.contains("X-P=2"), "{r}");
    assert!(!r.contains("999"), "{r}");
}
