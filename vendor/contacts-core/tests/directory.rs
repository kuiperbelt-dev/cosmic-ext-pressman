mod common;
use contacts_core::*;

fn vcard(uid: &str, lines: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\n{lines}END:VCARD\r\n")
}

fn person(family: &str, given: &str) -> String {
    vcard(
        &format!("{given}-{family}"),
        &format!("N:{family};{given};;;\r\nFN:{given} {family}\r\n"),
    )
}

fn dir_with(cards: &[(&str, String)]) -> Directory {
    let mut d = Directory::new();
    for (i, (book, text)) in cards.iter().enumerate() {
        let uid = Card::parse(text).contact().uid.clone();
        let _ = i;
        d.put(ContactId::new(book, &uid), Card::parse(text));
    }
    d
}

/// Headings as letters and contacts as display names.
fn layout(d: &Directory, scope: Scope<'_>) -> Vec<String> {
    d.rows(scope)
        .iter()
        .map(|r| match r {
            Row::Heading(h) => format!("[{}]", h.0),
            Row::Contact(e) => e.contact().display_name.clone(),
        })
        .collect()
}

fn found(d: &Directory, q: &str) -> Vec<String> {
    d.search(q, Scope::All)
        .iter()
        .map(|h| h.entry.contact().display_name.clone())
        .collect()
}

#[test]
fn the_same_uid_in_two_books_is_two_contacts() {
    let mut d = Directory::new();
    d.put(
        ContactId::new("a", "u1"),
        Card::parse(&vcard("u1", "FN:Ann\r\nN:;Ann;;;\r\n")),
    );
    d.put(
        ContactId::new("b", "u1"),
        Card::parse(&vcard("u1", "FN:Ann B\r\nN:;Ann B;;;\r\n")),
    );
    assert_eq!(d.len(), 2);
    assert_eq!(layout(&d, Scope::All), ["[A]", "Ann", "Ann B"]);
    d.remove(&ContactId::new("a", "u1"));
    assert_eq!(layout(&d, Scope::All), ["[A]", "Ann B"]);
}

#[test]
fn batches_add_change_and_remove() {
    let mut d = Directory::new();
    let id = |u: &str| ContactId::new("b", u);
    let r = d.apply(Batch {
        put: vec![
            (id("1"), vcard("1", "FN:Ann\r\nN:;Ann;;;\r\n")),
            (id("2"), vcard("2", "FN:Bob\r\nN:;Bob;;;\r\n")),
        ],
        remove: vec![],
    });
    assert_eq!(
        r,
        Applied {
            added: 2,
            changed: 0,
            removed: 0,
            skipped: 0
        }
    );
    let r = d.apply(Batch {
        put: vec![
            (id("2"), vcard("2", "FN:Zoe\r\nN:;Zoe;;;\r\n")),
            (id("3"), vcard("3", "FN:Cy\r\nN:;Cy;;;\r\n")),
        ],
        remove: vec![id("1"), id("nope")],
    });
    assert_eq!(
        r,
        Applied {
            added: 1,
            changed: 1,
            removed: 1,
            skipped: 0
        }
    );
    assert_eq!(layout(&d, Scope::All), ["[C]", "Cy", "[Z]", "Zoe"]);
    assert_eq!(found(&d, "bob"), Vec::<String>::new());
    assert_eq!(found(&d, "zoe"), ["Zoe"]);
    assert_eq!(d.get(&id("2")).unwrap().contact().display_name, "Zoe");
}

#[test]
fn removing_a_book_removes_only_its_cards_and_slots_are_reused() {
    let mut d = dir_with(&[
        ("a", person("A", "One")),
        ("b", person("B", "Two")),
        ("a", person("C", "Three")),
    ]);
    assert_eq!(d.remove_book("a"), 2);
    assert_eq!(layout(&d, Scope::All), ["[T]", "Two B"]);
    d.put(
        ContactId::new("a", "x"),
        Card::parse(&vcard("x", "FN:New\r\nN:;New;;;\r\n")),
    );
    assert_eq!(layout(&d, Scope::All), ["[N]", "New", "[T]", "Two B"]);
}

// ---- search ----

fn people() -> Directory {
    dir_with(&[
        (
            "b",
            vcard(
                "1",
                "N:Marsh;Mara;;;\r\nFN:Mara Marsh\r\nEMAIL:mara@x.example\r\n",
            ),
        ),
        (
            "b",
            vcard("2", "N:Lee;Ann Marie;;;\r\nFN:Ann Marie Lee\r\n"),
        ),
        (
            "b",
            vcard(
                "3",
                "N:Summers;Sam;;;\r\nFN:Sam Summers\r\nNICKNAME:Marty\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "4",
                "N:Tyler;Tim;;;\r\nFN:Tim Tyler\r\nORG:Marlin Boats\r\n",
            ),
        ),
        (
            "b",
            vcard("5", "N:Ng;Ola;;;\r\nFN:Ola Ng\r\nEMAIL:ola@mar.example\r\n"),
        ),
        (
            "b",
            vcard(
                "6",
                "N:Ode;Ned;;;\r\nFN:Ned Ode\r\nNOTE:Met Mara at the fair\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "7",
                "N:Roe;Rae;;;\r\nFN:Rae Roe\r\nADR:;;5 Mar Street;Sampleton;;;\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "8",
                "N:Pine;Pat;;;\r\nFN:Pat Pine\r\nTEL:+1 (555) 010-0200\r\n",
            ),
        ),
        ("b", vcard("9", "N:Smarts;Sue;;;\r\nFN:Sue Smarts\r\n")),
    ])
}

#[test]
fn accents_and_case_are_ignored_in_the_query_and_in_the_data() {
    let d = dir_with(&[
        (
            "b",
            vcard(
                "1",
                "N:M\u{fc}ller;Jos\u{e9};;;\r\nFN:Jos\u{e9} M\u{fc}ller\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "2",
                "N:Sm\u{f8}rrebr\u{f8}d;Jens;;;\r\nFN:Jens Sm\u{f8}rrebr\u{f8}d\r\n",
            ),
        ),
        (
            "b",
            vcard("3", "N:Stra\u{df}e;Anna;;;\r\nFN:Anna Stra\u{df}e\r\n"),
        ),
    ]);
    assert_eq!(found(&d, "JOSE"), ["Jos\u{e9} M\u{fc}ller"]);
    assert_eq!(found(&d, "muller"), ["Jos\u{e9} M\u{fc}ller"]);
    assert_eq!(found(&d, "M\u{dc}LLER"), ["Jos\u{e9} M\u{fc}ller"]);
    assert_eq!(found(&d, "smorrebrod"), ["Jens Sm\u{f8}rrebr\u{f8}d"]);
    assert_eq!(found(&d, "strasse"), ["Anna Stra\u{df}e"]);
    assert_eq!(d.search("strasse", Scope::All)[0].score, 1000);
    assert_eq!(found(&d, "stra\u{df}e"), ["Anna Stra\u{df}e"]);
}

#[test]
fn several_words_must_all_match_and_a_full_name_prefix_ranks_highest() {
    let d = people();
    assert_eq!(found(&d, "ann lee"), ["Ann Marie Lee"]);
    assert_eq!(found(&d, "lee ann"), ["Ann Marie Lee"]);
    assert_eq!(found(&d, "marsh mara"), ["Mara Marsh"]);
    assert_eq!(found(&d, "mara zzz"), Vec::<String>::new());
    let hits = d.search("ann marie", Scope::All);
    assert_eq!((hits[0].score, hits.len()), (1000, 1));
    let hits = d.search("lee ann", Scope::All);
    assert_eq!(hits[0].score, 1000);
    let hits = d.search("marie lee", Scope::All);
    assert_eq!(hits[0].score, 900);
}

#[test]
fn phone_digits_match_with_any_formatting_and_with_or_without_the_country_code() {
    let d = people();
    for q in [
        "5550100200",
        "555 010",
        "(555) 010-0200",
        "+1 555 010 0200",
        "0100200",
        "555-010-0200",
        "+15550100200",
    ] {
        assert_eq!(found(&d, q), ["Pat Pine"], "{q}");
    }
    assert_eq!(found(&d, "+44 555 010 0200"), ["Pat Pine"]);
    assert_eq!(found(&d, "55"), Vec::<String>::new());
    assert_eq!(found(&d, "5550199"), Vec::<String>::new());
    assert_eq!(d.search("555", Scope::All)[0].field, MatchField::Phone);
}
