//! Defects found in review, each as the input that showed it: values compared by meaning and by exact text,
//! pictures that are links, shared label groups, odd charsets, and edits that must stick.

use contacts_core::raw::*;
use contacts_core::*;
fn c3(b: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\n{b}END:VCARD\r\n"
    ))
}
fn c2(b: &str) -> Card {
    Card::parse(&format!("BEGIN:VCARD\r\nVERSION:2.1\r\n{b}END:VCARD\r\n"))
}
fn t(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}
fn png(b: &[u8]) -> PhotoEdit {
    PhotoEdit::Replace {
        bytes: b.to_vec(),
        mime: "image/png".into(),
    }
}

#[test]
fn vanity_number_lost_present() {
    let o = c3("FN:A\r\nTEL;TYPE=WORK:1-800-FLOWERS\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "1-800-PLUMBER".into();
    let e = apply(&o, &f);
    assert!(!edit_present(&o, &e, &o));
}
#[test]
fn category_rename_accent() {
    let o = c3("FN:A\r\nCATEGORIES:Resume,friends\r\n");
    let mut f = Form::from_card(&o);
    f.categories = vec!["Résumé".into(), "Friends".into()];
    assert!(t(&apply(&o, &f)).contains("Résumé"));
}
#[test]
fn nickname_unedited_dropped_by_merge() {
    let o = c3("FN:A\r\nNICKNAME:Jose,José\r\nTITLE:x\r\n");
    let mut f = Form::from_card(&o);
    f.title = "y".into();
    let r = merge(&o, &f, &o);
    assert!(r.is_clean());
    assert!(
        t(&r.apply(&o)).contains("NICKNAME:Jose,José"),
        "{}",
        t(&r.apply(&o))
    );
}
#[test]
fn latin2_untouched_family() {
    let o = c2("N;CHARSET=ISO-8859-2;ENCODING=QUOTED-PRINTABLE:Dvo=F8=E1k;Jan\r\n");
    let mut f = Form::from_card(&o);
    f.name.given = "Petr".into();
    let r = t(&apply(&o, &f));
    assert!(
        r.contains("Dvo=C5=99=C3=A1k") || r.contains("Dvo=F8=E1k;") && r.contains("8859-2"),
        "{r}"
    );
}
#[test]
fn fold_hang() {
    let mut v = b"BEGIN:VCARD\r\nVERSION:3.0\r\nTEL;X-EVOLUTION-E164=1:".to_vec();
    v.extend(std::iter::repeat_n(0xa4u8, 400));
    v.extend(b"\r\nEND:VCARD\r\n");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let c = Card::from_bytes(&v);
        let r = repair(&c);
        let _ = tx.send(r.bytes().len());
    });
    assert!(
        rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok(),
        "repair did not finish"
    );
}
#[test]
fn their_web_photo_overwritten_silently() {
    let b = c3("FN:A\r\nPHOTO;ENCODING=b;TYPE=PNG:AQID\r\n");
    let th = c3("FN:A\r\nPHOTO;VALUE=uri:https://p.example/new.png\r\n");
    let mut f = Form::from_card(&b);
    f.photo = png(&[7]);
    assert!(!merge(&b, &f, &th).is_clean());
}
#[test]
fn draft_reopened_shifted_lines() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:111\r\nTEL;TYPE=WORK:222\r\n");
    let th = c3("FN:A\r\nTEL;TYPE=HOME:111\r\nTEL;TYPE=WORK:333\r\n");
    let mut f = Form::from_card(&o);
    f.phones.remove(0); // delete 111; theirs changes 222 to 333
    let good = merge(&o, &f, &th);
    println!("live: {:?} {}", good.clashes, t(&good.apply(&th)));
    let e = apply(&o, &f);
    let m = merge(&o, &Form::from_draft(&o, &e), &th);
    println!("draft: {:?} {}", m.clashes, t(&m.apply(&th)));
    assert!(m.is_clean() && t(&m.apply(&th)).contains("333"));
    let u = Undo::new(&e, &o).against(&th, &NoPhotos);
    println!("via undo {:?} {}", u.clashes, t(&u.apply(&th)));
}
