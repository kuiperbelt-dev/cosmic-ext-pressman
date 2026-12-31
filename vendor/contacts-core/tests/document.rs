mod common;
use contacts_core::{Card, Document};

#[test]
fn every_fixture_writes_back_the_same_bytes() {
    let all = common::all_fixtures();
    assert_eq!(all.len(), 14);
    for (name, bytes) in all {
        assert_eq!(Card::from_bytes(&bytes).bytes(), &bytes[..], "{name}");
    }
}

#[test]
fn quoted_printable_soft_breaks_join_into_one_line() {
    let d = Document::parse(&common::load("06"));
    let note = d.logical(6).unwrap();
    assert_eq!(
        &note[..],
        b"NOTE;ENCODING=QUOTED-PRINTABLE:First line=0D=0ASecond line, with = sign: 1=3D1=0D=0A"
    );
}

#[test]
fn replacing_one_line_leaves_every_other_line_untouched() {
    let original = common::load("12");
    let mut d = Document::parse(&original);
    let before: Vec<Vec<u8>> = (0..d.len()).map(|i| d.line(i).unwrap().to_vec()).collect();
    assert!(d.replace_line(2, b"FN:A much longer replacement line\r\n"));
    assert_eq!(d.len(), before.len());
    for (i, old) in before.iter().enumerate() {
        if i != 2 {
            assert_eq!(d.line(i).unwrap(), &old[..], "line {i}");
        }
    }
    assert_eq!(d.line(2).unwrap(), b"FN:A much longer replacement line\r\n");
    let mut expect = Vec::new();
    for (i, l) in before.iter().enumerate() {
        expect.extend_from_slice(if i == 2 {
            b"FN:A much longer replacement line\r\n"
        } else {
            &l[..]
        });
    }
    assert_eq!(d.bytes(), &expect[..]);
    assert!(!d.replace_line(99, b"X:1\r\n"));
}
