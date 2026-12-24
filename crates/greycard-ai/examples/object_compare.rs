//! The Object mask as it was and as it is, on one picture and the same
//! prompts, side by side:
//!
//! ```text
//! object_compare IMAGE OUT_DIR [--box X0,Y0,X1,Y1]... [--add X,Y]... [--cut X,Y]...
//! ```
//!
//! `IMAGE` is a JPEG, PNG, or TIFF at full size (a raw's own export);
//! every coordinate is a fraction of it, from the top left. `--add` is a
//! left click, `--cut` a right click. The pictures written to `OUT_DIR`
//! are `greycard_ai::object::compare`'s; the times go to the terminal.
//!
//! The new mask's numbers can be tried without a build: `--scale`,
//! `--min-crop`, `--max-crop`, `--max-area`, `--radius MIN,MAX`,
//! `--eps`, `--sharpen`, `--agree`, `--near`, `--most-taken`, and
//! `--gone`, each over its constant in `greycard_ai::object`.
//!
//! The models are the editor's, or those of the store `GREYCARD_MODELS`
//! names. For the trial of the two masks: goes when it is over.

use std::path::Path;
use std::time::Instant;

use greycard_ai::object::{self, OnPicture, Tuning, Views, compare};
use greycard_ai::sam::MASK;
use greycard_ai::{Prompt, Provider, Rgb8, SAM, SAM_LARGE, Sam, Store, refine, sam3};

fn numbers<const N: usize>(name: &str, given: Option<String>) -> [f32; N] {
    let given = given.unwrap_or_default();
    let read: Option<Vec<f32>> = given.split(',').map(|v| v.trim().parse().ok()).collect();
    read.and_then(|v| v.try_into().ok()).unwrap_or_else(|| {
        eprintln!("{name} wants {N} number(s) with commas between, not {given:?}");
        std::process::exit(2);
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut paths, mut prompts, mut t) = (Vec::new(), Vec::new(), Tuning::default());
    let mut model = &SAM;
    while let Some(a) = args.next() {
        let one = |args: &mut dyn Iterator<Item = String>| numbers::<1>(&a, args.next())[0];
        match a.as_str() {
            "--box" => {
                let [x0, y0, x1, y1] = numbers(&a, args.next());
                prompts.push(Prompt::Box { x0, y0, x1, y1 });
            }
            "--add" | "--cut" => {
                let [x, y] = numbers(&a, args.next());
                let positive = a == "--add";
                prompts.push(Prompt::Point { x, y, positive });
            }
            "--large" => model = &SAM_LARGE,
            "--radius" => {
                let [least, most] = numbers(&a, args.next());
                t.radius = (least as usize, most as usize);
            }
            "--scale" => t.crop_scale = one(&mut args),
            "--min-crop" => t.min_crop = one(&mut args),
            "--max-crop" => t.max_crop_fraction = one(&mut args),
            "--max-area" => t.max_crop_area = one(&mut args),
            "--eps" => t.eps = one(&mut args),
            "--sharpen" => t.sharpen = one(&mut args),
            "--agree" => t.agree = one(&mut args),
            "--near" => t.near = one(&mut args),
            "--most-taken" => t.most_taken = one(&mut args),
            "--gone" => t.gone = one(&mut args),
            _ if a.starts_with("--") => {
                eprintln!("no such option: {a}");
                std::process::exit(2);
            }
            _ => paths.push(a),
        }
    }
    let ([image, out], false) = (&paths[..], prompts.is_empty()) else {
        eprintln!(
            "usage: object_compare IMAGE OUT_DIR [--box X0,Y0,X1,Y1]... [--add X,Y]... [--cut X,Y]... \
             [--large]"
        );
        std::process::exit(2);
    };

    let read = image::open(image).expect("the picture").to_rgb8();
    let frame = (read.width() as usize, read.height() as usize);
    let picture = Rgb8::new(frame.0, frame.1, read.into_raw());
    let store = match std::env::var_os("GREYCARD_MODELS") {
        Some(root) => Store::at(root),
        None => Store::user().expect("the editor's model store"),
    };
    let start = Instant::now();
    let mut sam = Sam::load_model(&store, model, &Provider::available()).expect("SAM");
    let (encoder, decoder) = sam.providers();
    println!(
        "{image}: {}x{}, {} on {}/{} in {:.2}s",
        frame.0,
        frame.1,
        model.id,
        encoder.name(),
        decoder.name(),
        start.elapsed().as_secs_f64()
    );

    let preview = OnPicture {
        sam: &mut sam,
        picture: &picture,
    }
    .preview();
    let raster = (2048, (2048 * frame.1 + frame.0 / 2) / frame.0);

    let start = Instant::now();
    let embedding = sam.embed(&preview).expect("the old embedding");
    let encode = start.elapsed().as_secs_f64();
    let at = Instant::now();
    // The old way made no object of clicks that only take away.
    let legacy = sam.decode_legacy(&embedding, &prompts);
    let decode = at.elapsed().as_secs_f64();
    let at = Instant::now();
    let (w, h) = (preview.width, preview.height);
    let legacy = match legacy {
        Ok((mask, _)) => refine(&mask, &preview.luma(), w, h, (w / MASK).max(2), 1e-3),
        Err(e) => {
            println!("legacy: no mask ({e})");
            greycard_ai::Mask::new(1, 1, vec![0.0])
        }
    }
    .resampled(raster.0, raster.1);
    println!(
        "legacy: encode {encode:.3}s, decode {decode:.3}s, refine {:.3}s, total {:.3}s",
        at.elapsed().as_secs_f64(),
        start.elapsed().as_secs_f64()
    );

    let (fw, fh) = (frame.0 as f32, frame.1 as f32);
    let placed: Vec<Prompt> = prompts
        .iter()
        .map(|p| match *p {
            Prompt::Point { x, y, positive } => Prompt::Point {
                x: x * fw,
                y: y * fh,
                positive,
            },
            Prompt::Box { x0, y0, x1, y1 } => Prompt::Box {
                x0: x0.min(x1) * fw,
                y0: y0.min(y1) * fh,
                x1: x0.max(x1) * fw,
                y1: y0.max(y1) * fh,
            },
        })
        .collect();
    let start = Instant::now();
    let mut sight = OnPicture {
        sam: &mut sam,
        picture: &picture,
    };
    let mut views = Views::default();
    let found = object::find(&mut sight, &mut views, 0, &placed, frame, &t).expect("a mask");
    let new = greycard_ai::Mask::new(raster.0, raster.1, sam3::draw(&found.pieces, frame, raster));
    let r = &found.report;
    println!(
        "new:    encode {:.3}s ({} run), decode {:.3}s ({} run), refine {:.3}s, total {:.3}s; {:?}",
        r.encode,
        r.encodes,
        r.decode,
        r.decodes,
        r.refine,
        start.elapsed().as_secs_f64(),
        r.crops
    );

    let out = Path::new(out);
    std::fs::create_dir_all(out).expect("the folder for the pictures");
    for (name, p) in compare::pictures(&preview, &prompts, &legacy, &new) {
        let color = image::ExtendedColorType::Rgb8;
        image::save_buffer(
            out.join(name),
            &p.data,
            p.width as u32,
            p.height as u32,
            color,
        )
        .expect("a picture written");
    }
    println!("wrote {}", out.join("side_by_side.png").display());
}
