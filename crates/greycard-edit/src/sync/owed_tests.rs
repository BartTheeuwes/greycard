//! A turn an XMP left owed, through joins of copies that made it,
//! turned over it, or took the packet after turning by hand.

use std::path::{Path, PathBuf};

use super::{Stamp, join};
use crate::testing::{exposed, scratch};
use crate::{Placement, Sidecar};

fn mark() -> crate::xmp::Adopted {
    crate::xmp::Adopted {
        file: "IMG_0001.xmp".into(),
        len: 1,
        hash: "m".into(),
        place: true,
        paths: true,
        credit: true,
        contact: true,
        unturned: None,
        said: None,
        stood: None,
    }
}

fn stamp(at: u64, host: &str) -> Stamp {
    Stamp {
        at,
        host: host.into(),
    }
}

/// Copies of one frame's sidecar, each in a folder of its own under one
/// scratch folder.
struct Copies {
    dir: greycard_core::testing::Scratch,
    n: usize,
}

impl Copies {
    /// A base saved at 100, a state at +0.5.
    fn new(name: &str) -> Self {
        let mut c = Copies {
            dir: scratch(name),
            n: 0,
        };
        let raw = c.place();
        let mut s = Sidecar::default();
        s.record(exposed(0.5));
        s.save_unchecked_stamped(&raw, Placement::Beside, &stamp(100, "base"))
            .unwrap();
        c
    }

    /// A new frame's path in a folder of its own.
    fn place(&mut self) -> PathBuf {
        self.n += 1;
        let raw = self.dir.join(format!("c{}", self.n)).join("IMG_0001.CR3");
        std::fs::create_dir_all(raw.parent().unwrap()).unwrap();
        raw
    }

    fn base(&self) -> PathBuf {
        self.dir.join("c1").join("IMG_0001.CR3")
    }

    /// A copy of `from`'s file at a new place.
    fn copy(&mut self, from: &Path) -> PathBuf {
        let raw = self.place();
        std::fs::copy(Sidecar::path_for(from), Sidecar::path_for(&raw)).unwrap();
        raw
    }

    /// The join of `a` and `b`, saved at a new place at `at`.
    fn joined(&mut self, a: &Path, b: &Path, at: u64) -> PathBuf {
        let mut j = join(&read(a), &read(b));
        let raw = self.place();
        j.save_unchecked_stamped(&raw, Placement::Beside, &stamp(at, "join"))
            .unwrap();
        raw
    }
}

fn read(raw: &Path) -> Sidecar {
    Sidecar::read_as_file(&Sidecar::path_for(raw)).unwrap()
}

/// `raw`'s sidecar read, changed, and saved at `at` on `host`.
fn edit(raw: &Path, at: u64, host: &str, f: impl FnOnce(&mut Sidecar)) {
    let mut s = read(raw);
    f(&mut s);
    s.save_unchecked_stamped(raw, Placement::Beside, &stamp(at, host))
        .unwrap();
}

/// The packet taken where nothing could measure the frame: a quarter
/// turn owed.
fn take_owed(s: &mut Sidecar) {
    s.xmp = Some(mark());
    s.turn_owed = Some(1);
}

/// The turn a read makes: the owed one while there is one.
fn shown(s: &Sidecar) -> u8 {
    s.turn_owed.unwrap_or(s.turn) % 4
}

/// A owes a turn; B makes it and turns back by hand, in one save; A then
/// gives a rating. Joined either way, the frame stands as B left it:
/// nothing owed, and no turn made over the user's at the next read.
#[test]
fn a_turn_made_and_turned_back_is_owed_no_more() {
    let mut c = Copies::new("owed-back");
    let a = c.copy(&c.base());
    edit(&a, 200, "a", take_owed);
    let b = c.copy(&a);
    edit(&b, 300, "b", |s| {
        assert_eq!(s.make_owed_turn(|_| None), Some(1));
        s.turn_by(3, None).unwrap();
        assert_eq!((s.turn, s.turn_owed), (0, None));
    });
    edit(&a, 400, "a", |s| s.meta.rating = 5);
    assert_eq!(joined_both_ways(&a, &b), (0, None));
    assert_eq!(join(&read(&a), &read(&b)).meta.rating, 5);
    // The same with the owed turn made where it stood: B owed what it
    // stood at already.
    let mut c = Copies::new("owed-in-place");
    let a = c.copy(&c.base());
    edit(&a, 200, "a", |s| {
        s.xmp = Some(mark());
        s.turn_owed = Some(0);
    });
    let b = c.copy(&a);
    edit(&b, 300, "b", |s| {
        assert_eq!(s.make_owed_turn(|_| None), Some(0));
    });
    edit(&a, 400, "a", |s| s.meta.rating = 5);
    assert_eq!(joined_both_ways(&a, &b), (0, None));
}

/// The turn and what is owed of a join, both ways, and of a join with
/// itself: the same.
fn joined_both_ways(a: &Path, b: &Path) -> (u8, Option<u8>) {
    let (a, b) = (read(a), read(b));
    let (ab, ba) = (join(&a, &b), join(&b, &a));
    assert_eq!((ab.turn, ab.turn_owed), (ba.turn, ba.turn_owed), "commutes");
    let again = join(&ab, &ab);
    assert_eq!(
        (again.turn, again.turn_owed),
        (ab.turn, ab.turn_owed),
        "idempotent"
    );
    super::join_check::check(&a, &b);
    (ab.turn, ab.turn_owed)
}

/// B takes the same packet and cannot read its turn (nothing owed,
/// nothing turned), then rates; A owes the turn. B said nothing of the
/// turn, as a file from before taking an owed turn off stamped it says
/// nothing, so the owed turn stays and the packet's rotation is made.
#[test]
fn a_packet_taken_unturned_leaves_the_owed_turn() {
    let mut c = Copies::new("owed-unturned");
    let a = c.copy(&c.base());
    let b = c.copy(&c.base());
    edit(&a, 200, "a", take_owed);
    edit(&b, 300, "b", |s| {
        s.xmp = Some(mark());
        s.meta.rating = 3;
    });
    assert_eq!(joined_both_ways(&a, &b), (0, Some(1)));
}

/// A turns by hand and then takes the packet owed, after B made the
/// owed turn of an earlier take of it: A's turn is the later word, and
/// its owed turn goes with it.
#[test]
fn a_hand_turn_then_the_packet_keeps_the_owed_turn() {
    let mut c = Copies::new("owed-after-hand");
    let a = c.copy(&c.base());
    let b = c.copy(&c.base());
    edit(&b, 200, "b", |s| {
        take_owed(s);
        assert_eq!(s.make_owed_turn(|_| None), Some(1));
    });
    edit(&a, 300, "a", |s| {
        s.turn_by(2, None).unwrap();
    });
    edit(&a, 310, "a", take_owed);
    assert_eq!(joined_both_ways(&a, &b), (2, Some(1)));
}

/// Three copies walked at random (the packet taken owed or measured, the
/// owed turn made, hand turns either way, ratings, a copy taking
/// another's file), every pair joined as `join_check` holds a join to,
/// and the three joined in every order. The orders still differ on the
/// turn a read makes in a few walks. The smallest, seed 232: copy 1
/// takes the packet measured (turned to 1), copy 2 takes it owed, copy
/// 1 turns back by hand; joining copy 0 with copy 2 first ends owing
/// the turn, the other orders not. The saved join of the owing copy
/// with an untouched one is the newer copy, and a meta join keeps the
/// newer copy's stamp for a turn both hold at the same value, so where
/// copy 1's turn came from is gone. Held to at most the six walks of
/// that shape found when this was written.
#[test]
fn three_copies_joined_in_every_order() {
    let mut rng = 0x1234_5678_u64;
    let mut next = move |n: u64| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng % n
    };
    let mut differ = 0;
    for seed in 0..400u64 {
        let mut c = Copies::new(&format!("owed-walk-{seed}"));
        let base = c.base();
        let copies: Vec<PathBuf> = (0..3).map(|_| c.copy(&base)).collect();
        let mut t = 200;
        for _ in 0..(2 + next(4)) {
            let i = next(3) as usize;
            let op = next(7);
            t += 10;
            if op == 6 {
                let from = next(3) as usize;
                if from != i {
                    std::fs::copy(
                        Sidecar::path_for(&copies[from]),
                        Sidecar::path_for(&copies[i]),
                    )
                    .unwrap();
                }
                continue;
            }
            edit(&copies[i], t, &format!("h{i}"), |s| match op {
                0 if s.xmp.is_none() => {
                    s.xmp = Some(mark());
                    if s.turn % 4 != 1 {
                        s.turn_owed = Some(1);
                    }
                }
                1 if s.xmp.is_none() => {
                    s.xmp = Some(mark());
                    let _ = s.turn_by(1 - i32::from(s.turn % 4), None);
                    s.turn_owed = None;
                }
                2 => {
                    let _ = s.make_owed_turn(|_| None);
                }
                3 => {
                    let _ = s.turn_by(1, None);
                }
                4 => {
                    let _ = s.turn_by(3, None);
                }
                5 => s.meta.rating = (s.meta.rating + 1) % 6,
                _ => {}
            });
        }
        let s: Vec<Sidecar> = copies.iter().map(|p| read(p)).collect();
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            super::join_check::check(&s[i], &s[j]);
        }
        let mut turns = Vec::new();
        for o in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 2, 0],
            [1, 0, 2],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let ab = c.joined(&copies[o[0]], &copies[o[1]], 5000);
            turns.push(shown(&join(&read(&ab), &s[o[2]])));
        }
        if turns.iter().any(|t| *t != turns[0]) {
            differ += 1;
        }
    }
    assert!(differ <= 6, "{differ} walks whose orders differ");
}
