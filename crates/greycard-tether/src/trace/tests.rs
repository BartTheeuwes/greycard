use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::canon::events::fixtures as eos_fixtures;
use crate::codes::response;
use crate::data::fixtures::{device_info, object_info};
use crate::layout::fixtures as windows;
use crate::mock::{Mock, Step};
use crate::props::fixtures::{description, listed, text};
use crate::sony::properties::fixtures::{answer, sony};
use crate::wire::noise::feed;
use crate::wire::{Params, build};

/// What a camera must not give away here.
const SECRET: &str = "Owner Q";

/// A record we can read after the transport is gone.
#[derive(Clone, Default)]
struct Page(Rc<RefCell<Vec<u8>>>);

impl Write for Page {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The record of these exchanges.
fn record(maker: Maker, redact: Redact, steps: Vec<Step>, asked: &[(u16, &[u32])]) -> String {
    let page = Page::default();
    let mut traced = Traced::new(Mock::new(steps), Some(maker), redact, page.clone());
    for (operation, params) in asked {
        let command = Command {
            operation: *operation,
            transaction: 1,
            params: Params::read(&build::words(params)),
        };
        let mut sink = Vec::new();
        let limit = 1 << 20;
        let data = Data::In {
            sink: &mut sink,
            limit,
        };
        traced.transact(&command, data).unwrap();
    }
    drop(traced);
    let bytes = page.0.borrow().clone();
    String::from_utf8(bytes).unwrap()
}

/// Whether the text's bytes are in a record, in one byte a letter or in
/// two.
fn tells(record: &str, text: &str) -> bool {
    let hex = |bytes: Vec<u8>| {
        let all: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
        all.join(" ")
    };
    let wide = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [hex(text.as_bytes().to_vec()), hex(wide), text.into()]
        .iter()
        .any(|form| record.contains(form.as_str()))
}

/// Every place we know a text of the owner's to be in.
fn private() -> Vec<(Maker, u16, Vec<u32>, Vec<u8>)> {
    let info = |maker: &str| {
        let mut data = device_info(6, "", maker, "Body", &[0x1001]);
        // In place of the fixture's own serial number.
        data.truncate(data.len() - build::string("0123").len());
        data.extend(build::string(SECRET));
        data
    };
    let property = |property: u32, value: &[u8]| {
        let mut body = build::words(&[property]);
        body.extend(value);
        eos_fixtures::record(eos::code::PROPERTY, &body)
    };
    let mut hidden_array = vec![0x00, 0xD3, 2, 0x40, 0, 1];
    hidden_array.extend([0; 4]);
    hidden_array.extend((SECRET.len() as u32).to_le_bytes());
    hidden_array.extend(SECRET.as_bytes());
    hidden_array.push(0);
    let sony_text = [&[0x01, 0xD3, 0xFF, 0xFF, 0, 1][..], &text(0, SECRET)[5..]].concat();
    vec![
        (Maker::Nikon, op::GET_DEVICE_INFO, vec![], info("Nikon")),
        (Maker::Sony, op::GET_DEVICE_INFO, vec![], info("Sony")),
        (
            Maker::Nikon,
            op::GET_OBJECT_INFO,
            vec![1],
            object_info(0x3000, 9, SECRET),
        ),
        (
            Maker::Nikon,
            op::GET_DEVICE_PROP_DESC,
            vec![0xD072],
            text(0xD072, SECRET),
        ),
        (
            Maker::Nikon,
            op::GET_DEVICE_PROP_VALUE,
            vec![0xD072],
            build::string(SECRET),
        ),
        (
            Maker::Canon,
            canon::op::GET_EVENT,
            vec![],
            eos_fixtures::answer(&[
                property(0xD115, SECRET.as_bytes()),
                property(canon::property::ISO, &[0x48, 0, 0, 0]),
                eos_fixtures::record(0xC1F6, SECRET.as_bytes()),
            ]),
        ),
        (
            Maker::Sony,
            sony::op::GET_ALL_PROPERTIES,
            vec![],
            answer(&[
                sony(0xD218, 1, 0, 2, 90, &[0]),
                hidden_array,
                sony_text,
                sony(0xD21E, 6, 1, 1, 400, &listed(6, &[100, 400])),
            ]),
        ),
        // An operation nobody here knows.
        (Maker::Nikon, 0x9999, vec![], SECRET.as_bytes().to_vec()),
    ]
}

#[test]
fn what_is_the_owners_is_taken_out_and_only_then() {
    for (maker, operation, params, data) in private() {
        let told = |redact| {
            let step = Step::data(operation, &params, data.clone());
            record(maker, redact, vec![step], &[(operation, &params)])
        };
        let out = told(Redact::Yes);
        assert!(!tells(&out, SECRET), "{operation:04x}: {out}");
        assert!(out.contains("[removed, "), "{operation:04x}: {out}");
        // The test would see it if it were there.
        assert!(tells(&told(Redact::No), SECRET), "{operation:04x}");
    }
}

#[test]
fn what_we_need_is_still_there() {
    let last = |maker, operation, data| {
        let step = Step::data(operation, &[], data);
        record(maker, Redact::Yes, vec![step], &[(operation, &[])])
    };
    let [.., eos, all, _] = private().try_into().ok().map(|a: [_; 8]| a).unwrap();
    let out = last(Maker::Canon, eos.1, eos.3);
    assert!(out.contains("10 00 00 00 89 c1 00 00 03 d1 00 00 48 00 00 00"));
    let out = last(Maker::Sony, all.1, all.3);
    // The ISO, after the texts.
    assert!(out.contains("1e d2 06 00 01 01 00 00 00 00 90 01 00 00 02 02 00"));
    let out = last(
        Maker::Nikon,
        op::GET_DEVICE_INFO,
        device_info(10, "", "Nikon", "Body", &[0x9207]),
    );
    assert!(tells(&out, "Body") && out.contains("07 92"));
    // The serial number: a count, four letters, and the end.
    assert!(out.contains("[removed, 11 bytes]"));
}

#[test]
fn a_text_that_ends_early_is_not_shown_by_mistake() {
    // Cut anywhere, a dataset that cannot be read must hide the more.
    for (maker, operation, params, data) in private() {
        for end in 0..data.len() {
            let command = Command {
                operation,
                transaction: 1,
                params: Params::read(&build::words(&params)),
            };
            let cut = &data[..end];
            let lines: Vec<String> = shown(Some(maker), &command, Way::Came, cut)
                .iter()
                .map(|part| part.line(cut))
                .collect();
            let lines = lines.join("\n");
            // Its first three letters are enough to tell.
            assert!(!tells(&lines, &SECRET[..3]), "{operation:04x} at {end}");
        }
    }
}

#[test]
fn a_list_with_a_false_count_shows_nothing_of_what_it_ran_into() {
    let told = |maker, operation, data: Vec<u8>| {
        let step = Step::data(operation, &[], data);
        record(maker, Redact::Yes, vec![step], &[(operation, &[])])
    };
    // Texts to choose from, one of them cut.
    let mut choices = text(0xD072, "");
    choices.pop();
    choices.extend([2, 3, 0]);
    choices.extend(build::string("A"));
    choices.push(40);
    choices.extend(&build::string(SECRET)[1..]);
    let out = told(Maker::Nikon, op::GET_DEVICE_PROP_DESC, choices);
    assert!(!tells(&out, SECRET), "{out}");
    // Numbers, and the next property's text read as more of them.
    let mut iso = sony(0xD21E, 6, 1, 1, 400, &listed(6, &[100, 400]));
    let count = iso.len() - 10;
    iso[count] = 0xFF;
    let name = [&[0x01, 0xD3, 0xFF, 0xFF, 0, 1][..], &text(0, SECRET)[5..]].concat();
    let out = told(
        Maker::Sony,
        sony::op::GET_ALL_PROPERTIES,
        answer(&[iso, name]),
    );
    assert!(!tells(&out, SECRET), "{out}");
}

#[test]
fn a_canons_file_names_are_taken_out() {
    use eos_fixtures::{CARD_1, added, added_64, added_64_long, transfer, transfer_64};
    const NAME: &str = "OWNR0001.CR3";
    for one in [
        added(1, 0xB108, 9, NAME),
        added_64(CARD_1, 1, 9, NAME),
        added_64_long(1, 0xB108, 9, NAME),
        transfer(1, 0xB108, 9, NAME),
        transfer_64(1, 9, NAME),
    ] {
        let told = |redact| {
            let step = Step::data(
                canon::op::GET_EVENT,
                &[],
                eos_fixtures::answer(std::slice::from_ref(&one)),
            );
            record(
                Maker::Canon,
                redact,
                vec![step],
                &[(canon::op::GET_EVENT, &[])],
            )
        };
        assert!(tells(&told(Redact::No), NAME));
        let out = told(Redact::Yes);
        assert!(!tells(&out, &NAME[..2]), "{out}");
        // The format and the size are shown.
        assert!(
            out.contains("08 b1 00 00") && out.contains("09 00 00 00"),
            "{out}"
        );
    }
}

#[test]
fn a_photo_is_counted_and_never_recorded() {
    let photo = SECRET.repeat(50).into_bytes();
    for (maker, operation) in [
        (Maker::Sony, op::GET_OBJECT),
        (Maker::Nikon, op::GET_PARTIAL_OBJECT),
        (Maker::Nikon, nikon::op::GET_PARTIAL_OBJECT),
        (Maker::Canon, canon::op::GET_PARTIAL_OBJECT),
        (Maker::Canon, 0x100A),
    ] {
        let step = Step::data(operation, &[], photo.clone());
        let out = record(maker, Redact::No, vec![step], &[(operation, &[])]);
        assert!(!tells(&out, SECRET));
        assert!(out.contains("350 bytes of a photo"), "{out}");
    }
}

#[test]
fn a_repeated_exchange_is_counted_and_a_long_answer_told_by_what_is_new() {
    let empty = || Step::data(0x941C, &[], vec![0, 0]);
    let out = record(
        Maker::Nikon,
        Redact::Yes,
        vec![
            empty(),
            empty(),
            empty(),
            Step::refused(0x941C, &[], response::DEVICE_BUSY),
        ],
        &[(0x941C, &[][..]); 4],
    );
    assert!(out.contains("the same 2 more times"), "{out}");
    assert!(out.contains("2019 device busy"), "{out}");
    assert_eq!(out.matches("  < 00 00").count(), 1);

    let all = |battery| {
        let same = sony(0xD21E, 6, 1, 1, 400, &[0]);
        let data = answer(&[sony(0xD218, 1, 0, 2, battery, &[0]), same]);
        Step::data(0x9209, &[], data)
    };
    let out = record(
        Maker::Sony,
        Redact::Yes,
        vec![all(90), all(89)],
        &[(0x9209, &[][..]); 2],
    );
    assert_eq!(out.matches("1e d2").count(), 1, "{out}");
    assert_eq!(out.matches("18 d2").count(), 2, "{out}");
    assert!(out.contains("2 as before"), "{out}");
}

#[test]
fn a_record_ends_when_it_is_full() {
    let page = Page::default();
    let mut out = Recorder::new(Box::new(page.clone()));
    out.written = FULL - 10;
    out.line("short");
    out.line("one too many");
    out.line("and another");
    drop(out);
    let text = String::from_utf8(page.0.borrow().clone()).unwrap();
    assert_eq!(text, "short\nThe record is full.\n");
}

#[test]
fn numbers_we_send_are_shown_and_a_text_is_counted() {
    let page = Page::default();
    let sent = vec![0x90, 1];
    let text = build::string(SECRET);
    let steps = [
        Step::sent(op::SET_DEVICE_PROP_VALUE, &[0x500F], sent.clone()),
        Step::sent(op::SET_DEVICE_PROP_VALUE, &[0xD072], text.clone()),
    ];
    let mut traced = Traced::new(
        Mock::new(steps),
        Some(Maker::Nikon),
        Redact::Yes,
        page.clone(),
    );
    for (property, data) in [(0x500F, sent), (0xD072, text)] {
        let command = Command {
            operation: op::SET_DEVICE_PROP_VALUE,
            transaction: 1,
            params: Params::from([property]),
        };
        traced.transact(&command, Data::Out(&data)).unwrap();
    }
    drop(traced);
    let out = String::from_utf8(page.0.borrow().clone()).unwrap();
    assert!(out.contains("  > 90 01\n"), "{out}");
    assert!(out.contains("  > [removed, 17 bytes]\n"), "{out}");
    assert_eq!(masked(SECRET), "[removed, 7 characters]");
}

#[test]
fn a_description_with_numbers_is_shown_whole() {
    let data = description(0x500F, 4, 1, 400, &listed(4, &[100, 400]));
    let step = Step::data(op::GET_DEVICE_PROP_DESC, &[0x500F], data);
    let asked: &[(u16, &[u32])] = &[(op::GET_DEVICE_PROP_DESC, &[0x500F])];
    let out = record(Maker::Nikon, Redact::Yes, vec![step], asked);
    assert!(!out.contains("removed"), "{out}");
}

#[test]
fn spoiled_data_is_recorded_without_a_panic() {
    for (maker, operation, params, data) in private() {
        let command = Command {
            operation,
            transaction: 1,
            params: Params::read(&build::words(&params)),
        };
        feed(&data, |bytes| {
            let mut end = 0;
            for part in shown(Some(maker), &command, Way::Came, bytes) {
                // Every byte is on one line, shown or counted.
                assert_eq!(part.at.start, end);
                assert!(part.show.iter().all(|s| s.end <= bytes.len()));
                end = part.at.end;
                part.line(bytes);
            }
            assert_eq!(end, bytes.len());
        });
    }
}

/// A number is private too where we do not know what it is: a serial
/// number, or a place.
#[test]
fn a_number_we_do_not_know_is_not_shown() {
    const SERIAL: i64 = 0x5A17_C3E9;
    let bytes = SERIAL.to_le_bytes()[..4].to_vec();
    let form = listed(6, &[SERIAL]);
    let mut changes = vec![2, 0, 0x07, 0xD2, 2, 0, 0, 0, 0x99, 0xD3];
    changes.extend(&bytes);
    let sony_like = answer(&[
        sony(0xD2FE, 6, 1, 1, SERIAL, &form),
        sony(0xD21E, 6, 1, 1, 400, &[0]),
    ]);
    for (maker, operation, asked, data, still) in [
        (
            Maker::Nikon,
            op::GET_DEVICE_PROP_DESC,
            0xD0FE,
            description(0xD0FE, 6, 1, SERIAL, &form),
            "fe d0 06 00 01",
        ),
        (
            Maker::Nikon,
            op::GET_DEVICE_PROP_VALUE,
            0xD0FE,
            bytes.clone(),
            "d0fe",
        ),
        (
            Maker::Sony,
            sony::op::GET_ALL_PROPERTIES,
            0,
            sony_like,
            "1e d2 06 00 01 01 00 00 00 00 90 01",
        ),
        (
            Maker::Fujifilm,
            op::GET_DEVICE_PROP_VALUE,
            fuji::property::CHANGES,
            changes,
            "07 d2 02 00 00 00",
        ),
    ] {
        let told = |redact| {
            let step = Step::data(operation, &[asked], data.clone());
            record(maker, redact, vec![step], &[(operation, &[asked])])
        };
        assert!(told(Redact::No).contains("e9 c3 17 5a"));
        let out = told(Redact::Yes);
        assert!(!out.contains("e9 c3"), "{out}");
        assert!(out.contains(still), "{out}");
    }
    // Dates, addresses, and network settings among those with names.
    for code in [0x5011, 0x501D, 0x501E, 0xD223, 0xD274] {
        assert!(!is_known(Some(Maker::Sony), code), "{code:x}");
    }
}

#[test]
fn a_dataset_of_the_systems_own_keeps_the_owners_too() {
    let told = |operation, data: Vec<u8>| {
        let step = Step::data(operation, &[], data);
        record(
            Maker::Canon,
            Redact::Yes,
            vec![step],
            &[(operation, &[][..])],
        )
    };
    for layout in windows::others() {
        let texts = ["Maker", "Body", "1.0", SECRET];
        let data = windows::device_info(layout, "a.com: 1;", &[0x1001, 0x9115], texts);
        let out = told(op::GET_DEVICE_INFO, data);
        assert!(!tells(&out, SECRET), "{layout:?}: {out}");
        assert!(tells(&out, "Body") && out.contains("01 10 15 91"));
    }
    for count in windows::other_counts() {
        let mut data = object_info(0xB108, 9, "");
        data.truncate(52);
        for text in [SECRET, "20261223T101500", "", ""] {
            data.extend(windows::text(count, text));
        }
        let out = told(op::GET_OBJECT_INFO, data);
        assert!(!tells(&out, SECRET), "{count:?}: {out}");
        assert!(out.contains("08 b1 00 00 09 00 00 00"), "{out}");
    }
}
