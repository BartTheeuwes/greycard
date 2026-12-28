use super::*;

/// Half the size the lengths are measured at: a cell of the model's is a
/// pixel.
const W: usize = 1024;
const H: usize = 256;

/// A picture of two colors by how much of each pixel is the first.
fn painted(share: &[f32], subject: [u8; 3], behind: [u8; 3]) -> Rgb8 {
    let mix = |s: f32| {
        std::array::from_fn::<u8, 3, _>(|k| {
            (behind[k] as f32 + (subject[k] as f32 - behind[k] as f32) * s).round() as u8
        })
    };
    Rgb8::new(W, H, share.iter().flat_map(|s| mix(*s)).collect())
}

/// `of` softened as the model's cells soften it: twice, over a window of
/// `2 r + 1`.
fn softened(of: &[f32], r: usize) -> Mask {
    let once = box_means(|i| [of[i]], W, H, r, |_, [v]| v);
    Mask::new(W, H, box_means(|i| [once[i]], W, H, r, |_, [v]| v))
}

/// A body on the left with strands a pixel wide out of it, one in five.
fn strands() -> Vec<f32> {
    let on = |x: usize, y: usize| x < 200 || (x < 222 && y.is_multiple_of(5));
    (0..W * H).map(|i| f32::from(on(i % W, i / W))).collect()
}

/// How far `mask` is off `truth` among the strands, on average.
fn off(mask: &Mask, truth: &[f32]) -> f32 {
    let (mut sum, mut n) = (0.0, 0);
    for y in 40..H - 40 {
        for x in 203..221 {
            sum += (mask.at(x, y) - truth[y * W + x]).abs();
            n += 1;
        }
    }
    sum / n as f32
}

/// The edge of something solid is the model's, to the bit: nothing filters
/// it, however strong the picture's own edges beside it.
#[test]
fn a_solid_edge_is_left_as_the_model_drew_it() {
    let disk = |i: usize| {
        let (x, y) = ((i % W) as f32 - 250.0, (i / W) as f32 - 130.0);
        (100.5 - x.hypot(y)).clamp(0.0, 1.0)
    };
    let matte = Mask::new(W, H, (0..W * H).map(disk).collect());
    let picture = painted(
        &(0..W * H).map(|i| f32::from(i % 7 < 3)).collect::<Vec<_>>(),
        [240, 230, 200],
        [30, 40, 60],
    );
    assert_eq!(drawn(matte.clone(), &picture).data, matte.data);
}

/// Strands finer than the model's cells are a gray band in its matte, and
/// come out one by one, as white and as dark as they are in the picture.
#[test]
fn strands_come_out_of_the_band_the_model_left() {
    let truth = strands();
    let matte = softened(&truth, 3);
    let picture = painted(&truth, [235, 215, 190], [50, 45, 40]);
    let made = drawn(matte.clone(), &picture);
    let filtered = refine_color(&matte, &picture, 3, FILTER.1);
    let (was, filter, now) = (
        off(&matte, &truth),
        off(&filtered, &truth),
        off(&made, &truth),
    );
    assert!(
        now < 0.2 * filter && now < 0.2 * was,
        "{was} {filter} {now}"
    );
    let (strand, between) = (made.at(212, 130), made.at(212, 132));
    assert!(strand > 0.8 && between < 0.1, "{strand} {between}");
}

/// Where the subject and what is behind it are one color the color says
/// nothing, and the band stays the model's own.
#[test]
fn one_color_all_over_leaves_the_band_to_the_model() {
    let matte = softened(&strands(), 3);
    let made = drawn(
        matte.clone(),
        &painted(&vec![1.0; W * H], [120, 110, 90], [0; 3]),
    );
    // Away from the frame's edge and the body's, a flat picture's filter
    // is a mean over its window.
    for y in 60..H - 60 {
        for x in 206..216 {
            let (a, b) = (made.at(x, y), matte.at(x, y));
            assert!((a - b).abs() < 0.12, "{x} {y}: {a} for {b}");
        }
    }
}

/// A dark chin under light fur, before a dark wood: by its color it would
/// be the wood's. The model says there is much of the subject there, so
/// its color is not heeded.
#[test]
fn a_part_of_the_backgrounds_color_stays_the_models() {
    let light = |i: usize| f32::from(i % W < 200);
    let picture = painted(
        &(0..W * H).map(light).collect::<Vec<_>>(),
        [235, 215, 190],
        [50, 45, 40],
    );
    // The chin: forty pixels more of the subject, dark as the wood, its
    // edge undecided over a wide band.
    let chin = |i: usize| ((245.0 - (i % W) as f32) / 60.0).clamp(0.0, 1.0);
    let matte = Mask::new(W, H, (0..W * H).map(chin).collect());
    let made = drawn(matte.clone(), &picture);
    for x in 205..240 {
        let (a, b) = (made.at(x, 130), matte.at(x, 130));
        assert!(a > b - 0.2, "{x}: {a} for {b}");
    }
}
