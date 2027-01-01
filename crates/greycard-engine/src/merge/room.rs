//! What an HDR merge holds at its most, reckoned before a frame is
//! walked. The policy is the panorama's ([`pano::walk_room`]): what the
//! system says is available, as read, with [`pano::KEEP_FREE`] left
//! over.
//!
//! The figures are the buffers', counted by the allocator
//! (`tests/hdr_room.rs`), in bytes a pixel of one frame. The number of
//! frames adds only the deghosting's lists, which end at a budget: a
//! frame is let go before the next is read.

use greycard_core::merge::ghost;
use greycard_core::merge::pano::Rect;
use greycard_core::raw::SensorLayout;
use greycard_edit::{Demosaic, Edit};

use super::pano::{self, Network};

/// Held from the reference's walk to the last frame's: the reference
/// (12) and its clip mask (1), the sums (16), and the CA fit (2).
const HELD: u64 = 31;
/// One frame's walk beside [`HELD`], the raw and its develop to camera
/// RGB: 30 to 34 counted, by the demosaic; and what each thread works in
/// ([`A_THREAD`]).
const WALK: u64 = 35;
/// [`WALK`] of a frame already demosaiced: its reading, 33 to 44 counted,
/// by the file's compression and the strips in hand at once.
const WALK_LINEAR: u64 = 45;
/// [`WALK`] under Mimizan, which searches its prior on the whole frame:
/// 242 to 246 counted.
const WALK_MIMIZAN: u64 = 250;
/// What a thread of the walk works in, whatever the frame: 2.7 MB
/// counted, AMaZE's.
const A_THREAD: u64 = 3_000_000;
/// A frame walked, with its mask.
const FRAME: u64 = 13;
/// The fit that says whether the frame moved, beside the frame: 20 1/3.
const FIT: u64 = 21;
/// The deghosting's marks and their blur, beside the frame.
const JUDGE: u64 = 16;

/// What a merge is reckoned on.
#[derive(Debug, Clone, Copy)]
pub struct Bracket {
    pub frames: usize,
    /// One frame's width and height.
    pub size: (usize, usize),
    /// Whether it may take out what moved.
    pub deghosts: bool,
    pub develop: Develop,
    /// Where the learned denoiser runs, with one.
    pub network: Option<Network>,
    /// The threads it runs on.
    pub threads: usize,
}

/// What a frame's walk does that its memory goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Develop {
    /// Demosaics it, by any but Mimizan.
    Demosaic,
    /// Demosaics it by Mimizan.
    Mimizan,
    /// Takes it as it is: it has no mosaic.
    Linear,
}

impl Develop {
    /// How a frame of `layout` is walked under `edit`.
    pub fn of(layout: &SensorLayout, edit: &Edit) -> Develop {
        match layout {
            SensorLayout::Cfa(p)
                if p.is_xtrans()
                    && matches!(edit.demosaic, Demosaic::Mimizan | Demosaic::MimizanBilinear) =>
            {
                Develop::Mimizan
            }
            SensorLayout::Cfa(_) => Develop::Demosaic,
            _ => Develop::Linear,
        }
    }

    /// The bytes a pixel its walk holds beside [`HELD`].
    fn walk(self) -> u64 {
        match self {
            Develop::Demosaic => WALK,
            Develop::Mimizan => WALK_MIMIZAN,
            Develop::Linear => WALK_LINEAR,
        }
    }
}

impl Bracket {
    /// `bytes` a pixel of one frame.
    fn of(&self, bytes: u64) -> u64 {
        (self.size.0 as u64)
            .saturating_mul(self.size.1 as u64)
            .saturating_mul(bytes)
    }

    /// The most the deghosting's lists hold of `frames` frames.
    fn lists(&self, frames: usize) -> u64 {
        if !self.deghosts {
            return 0;
        }
        self.of(ghost::ENTRY as u64)
            .saturating_mul(frames as u64)
            .min(ghost::BUDGET as u64)
    }

    /// One frame's walk. With the learned denoiser it is the panorama's
    /// ([`pano::walk_wants`]).
    fn walk(&self) -> u64 {
        if self.network.is_some() {
            let pixels = usize::try_from(self.of(1)).unwrap_or(usize::MAX);
            return pano::walk_wants(0, pixels, self.develop, self.network);
        }
        self.of(self.develop.walk())
            .saturating_add(A_THREAD.saturating_mul(self.threads as u64))
    }

    /// The bytes the merge wants at its peak: the largest of these, and
    /// a tenth over.
    ///
    /// - A frame's walk, beside [`HELD`] and the lists of those before
    ///   it;
    /// - its fit, beside the same;
    /// - its judging, with its own lists;
    /// - the file's writing, one strip in hand. The strips packed at
    ///   once are held to the same total ([`pano::packed_within`]).
    pub fn wants(&self) -> u64 {
        let before = self
            .of(HELD)
            .saturating_add(self.lists(self.frames.saturating_sub(2)));
        let judged = self
            .of(HELD + FRAME + JUDGE)
            .saturating_add(self.lists(self.frames.saturating_sub(1)));
        let all = before
            .saturating_add(self.walk().max(self.of(FRAME + FIT)))
            .max(judged)
            .max(pano::writing(self.size.0, self.size.1));
        all.saturating_add(all / 10)
    }

    /// [`Bracket::wants`] where the allocator keeps the large blocks it
    /// is given back and hands one out again only for another of about
    /// its size, as the Mac's seems to. Over that figure, what the kept
    /// blocks do not serve for: the writing's, a frame's samples, and a
    /// quarter of the walk, which holds blocks of many sizes. Set by a
    /// model of such an allocator, not measured on a Mac.
    pub fn wants_kept(&self) -> u64 {
        self.frame_kept(self.walk() / 4)
            .saturating_add(self.writing_kept())
    }

    /// [`Bracket::wants`] where the allocator keeps those blocks until it
    /// is told to give them back, as it is after each frame and before
    /// the writing: what one frame's keep over that figure, or the
    /// writing with the merge's samples (12 a pixel), where that is more.
    /// Never more than [`Bracket::wants_kept`]. By the same model, where
    /// Mimizan's search keeps two fifths of its walk.
    pub fn wants_until_told(&self) -> u64 {
        let frame = match self.develop {
            Develop::Mimizan => self.frame_kept(self.walk() / 5 * 2),
            Develop::Demosaic | Develop::Linear => self.frame_kept(self.walk() / 4),
        };
        frame
            .max(self.of(12).saturating_add(self.writing_kept()))
            .min(self.wants_kept())
    }

    /// [`Bracket::wants`], and what a frame's freed blocks do not serve
    /// for: its samples, and `of_walk` of its walk.
    fn frame_kept(&self, of_walk: u64) -> u64 {
        self.wants()
            .saturating_add(self.of(12))
            .saturating_add(of_walk)
    }

    /// What the writing keeps beside the merge's samples.
    fn writing_kept(&self) -> u64 {
        let (width, height) = self.size;
        let wants = self.wants();
        let strips = pano::strips_at_once(width, height, wants)
            .min(self.threads)
            .min(height.div_ceil(pano::STRIP_ROWS as usize));
        let region = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        pano::writing_kept(region, strips)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    fn bracket(frames: usize, size: (usize, usize), develop: Develop) -> Bracket {
        Bracket {
            frames,
            size,
            deghosts: true,
            develop,
            network: None,
            threads: 16,
        }
    }

    /// What real frames ask, the reserve with it, in tenths of a GB: the
    /// count stops mattering once the lists are full, so a hundred
    /// frames ask what four do.
    #[test]
    fn what_a_bracket_asks_goes_by_its_frames_size() {
        let asks = |frames, size, develop| {
            let b = bracket(frames, size, develop);
            let tenths = |bytes: u64| (bytes + pano::KEEP_FREE).div_ceil(GB / 10);
            (
                tenths(b.wants()),
                tenths(b.wants_until_told()),
                tenths(b.wants_kept()),
            )
        };
        let of = Develop::Demosaic;
        let of_24 = asks(4, (6000, 4000), of);
        assert_eq!(of_24, (34, 39, 51));
        assert_eq!(asks(100, (6000, 4000), of), of_24);
        let hundred = |size, develop| asks(100, size, develop);
        assert_eq!(hundred((8256, 5504), of), (50, 59, 77));
        assert_eq!(hundred((11656, 8742), of), (91, 112, 144));
        assert_eq!(hundred((7752, 5178), Develop::Mimizan), (141, 186, 187));
        assert_eq!(hundred((7752, 5178), Develop::Linear), (50, 60, 76));
    }

    /// Off, the lists are not asked for; the network is, over them; and a
    /// broken size is a large figure, not an overflow.
    #[test]
    fn a_bracket_asks_for_what_it_runs() {
        let on = bracket(5, (6000, 4000), Develop::Demosaic);
        let off = Bracket {
            deghosts: false,
            ..on
        };
        let lists = ghost::BUDGET as u64;
        assert_eq!(on.wants() - off.wants(), lists + lists / 10);
        let learned = Bracket {
            network: Some(Network::Card),
            ..on
        };
        assert!(learned.wants() > on.wants());
        let mimizan = Bracket {
            develop: Develop::Mimizan,
            ..learned
        };
        assert!(mimizan.wants() > learned.wants());
        // The network's picture beside Mimizan's search, not a second
        // walk.
        let plain = Bracket {
            network: None,
            ..mimizan
        };
        let over = mimizan.wants() - plain.wants();
        assert!(over < 40 * 24_000_000, "{over}");
        let broken = bracket(usize::MAX, (usize::MAX, usize::MAX), Develop::Mimizan);
        assert!(broken.wants() > 1 << 60 && broken.wants_kept() > 1 << 60);
        assert!(broken.wants_until_told() > 1 << 60);
    }
}
