//! The develop key's reading of the files an edit names (see
//! `greycard_edit::key`, which makes the key from them) and of the look
//! and profile directories the keys are made under.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use greycard_edit::camera::ProfileChoice;
use greycard_edit::key::{
    ASPECT_FRAME, CROP_DECIDED, DEPTH_VERSION, DEVELOP_RECIPE, FILM, HIGHLIGHT_FILL,
    HOT_PIXELS_AGGRESSIVE, LANDSCAPE_PIPELINE, LENS_BLUR, LINEAR_RAMP, LOOK_READ, MIDTONES_SHAPE,
    NEGATIVE_CONVERT, NEGATIVE_MEASURE, NEGATIVE_RANGE, OBJECT_PIPELINE, OUTPUT_SHARPEN,
    PART_PIPELINE, PERSON_EDGE, Read, SHARPEN_GUIDE, SKY_PIPELINE, SUBJECT_FINE, WHITES_SHAPE,
};
use greycard_edit::{DisplayCurve, Edit, LensChoice};

use crate::disk::touched;

/// The key of the picture `edit` makes, with the look and the profile
/// read from the user's directories: see `Edit::develop_key_with`.
pub fn develop_key(edit: &Edit, lenses: Option<&str>) -> u64 {
    develop_key_in(
        edit,
        crate::looks::store_dir().as_deref(),
        crate::profiles::store_dir().as_deref(),
        lenses,
    )
}

/// [`develop_key`] with the look and profile directories named.
pub fn develop_key_in(
    edit: &Edit,
    looks: Option<&Path>,
    profiles: Option<&Path>,
    lenses: Option<&str>,
) -> u64 {
    edit.develop_key_with(&read_in(edit, looks, profiles), lenses)
}

/// The files `edit`'s develop reads by name from the look and profile
/// directories, as its key takes them in: read now, and kept for
/// [`develop_key_kept`].
pub fn read_in(edit: &Edit, looks: Option<&Path>, profiles: Option<&Path>) -> Vec<Read> {
    named(edit, looks, profiles)
        .iter()
        .flat_map(Named::read)
        .collect()
}

/// [`develop_key_in`] with the files as they were last read for a key,
/// whichever edit that was for: nothing is looked at on disk, so the
/// window's thread may ask. `None` when one of them has not been read
/// yet, or not since [`forget_kept`].
pub fn develop_key_kept(
    edit: &Edit,
    looks: Option<&Path>,
    profiles: Option<&Path>,
    lenses: Option<&str>,
) -> Option<u64> {
    let named = named(edit, looks, profiles);
    let read = {
        let kept = KEPT.lock().ok()?;
        let read: Option<Vec<_>> = named.iter().map(|n| kept.read.get(n).cloned()).collect();
        read?.concat()
    };
    Some(edit.develop_key_with(&read, lenses))
}

/// What was read of the look and profile directories may no longer be
/// what is there: [`develop_key_kept`] waits for each file to be read
/// again.
pub fn forget_kept(looks: Option<&Path>, profiles: Option<&Path>) {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    for dir in [looks, profiles].into_iter().flatten() {
        kept.read.retain(|n, _| n.dir() != dir);
        *kept.forgotten.entry(dir.to_path_buf()).or_default() += 1;
    }
}

/// The files last read for each name an edit gave.
#[derive(Default)]
struct Kept {
    read: HashMap<Named, Vec<Read>>,
    /// How many times each directory's were let go ([`forget_kept`]): a
    /// read begun before is not kept.
    forgotten: HashMap<PathBuf, u64>,
}

static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);

/// What an edit names outside the sidecar, with the directory it is
/// read from.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Named {
    Look(PathBuf, String, DisplayCurve),
    Profile(PathBuf, String),
    /// An Adobe lens profile picked by hand, beside the camera profiles:
    /// read by its name, its folders joined by `/`, so only a plain path
    /// under the directory counts.
    Lens(PathBuf, String),
}

impl Named {
    fn dir(&self) -> &Path {
        match self {
            Named::Look(dir, ..) | Named::Profile(dir, _) | Named::Lens(dir, _) => dir,
        }
    }

    fn files(&self) -> Vec<PathBuf> {
        match self {
            // The look's own table, whichever extension is there, and
            // its variant for the edit's display curve: `look_under`
            // reads the variant when it declares the curve and the own
            // table otherwise, so a change to either may change the
            // picture.
            Named::Look(dir, name, curve) => crate::looks::tables_in(dir, name, *curve),
            Named::Profile(dir, name) => crate::profiles::path_in(Some(dir), name)
                .into_iter()
                .collect(),
            Named::Lens(dir, file) => greycard_core::profile_folder::join(dir, file)
                .into_iter()
                .collect(),
        }
    }

    fn read(&self) -> Vec<Read> {
        touched();
        let forgotten = |k: &Kept| k.forgotten.get(self.dir()).copied();
        let before = KEPT.lock().ok().and_then(|k| forgotten(&k));
        let read: Vec<Read> = self
            .files()
            .iter()
            .map(|path| Read {
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                contents: contents(path),
            })
            .collect();
        if let Ok(mut kept) = KEPT.lock()
            && forgotten(&kept) == before
        {
            kept.read.insert(self.clone(), read.clone());
        }
        read
    }
}

/// What the develop of `edit` reads outside the sidecar, by name.
/// Nothing for a directory there is none of.
fn named(edit: &Edit, looks: Option<&Path>, profiles: Option<&Path>) -> Vec<Named> {
    let mut out = Vec::new();
    if let (Some(name), Some(dir)) = (edit.look_lut.acting(), looks) {
        out.push(Named::Look(dir.into(), name.into(), edit.display_curve));
    }
    if let (ProfileChoice::Named(name), Some(dir)) = (&edit.camera.profile, profiles) {
        out.push(Named::Profile(dir.into(), name.clone()));
    }
    if let (LensChoice::Lcp(file), Some(dir)) = (&edit.lens.chosen, profiles)
        && edit.lens.enabled
        && edit.lens.profile
    {
        out.push(Named::Lens(dir.into(), file.clone()));
    }
    out
}

/// A file's contents as the key takes them: BLAKE3 of the whole file,
/// kept by its path, length and modification time so a table read
/// once is not hashed again for every frame that names it. A file
/// written in the last two seconds is read again whatever the cache
/// holds: a refit of the same length landing within one tick of the
/// filesystem's time (coarse on Windows) would otherwise keep the old
/// hash. `None` for a file that is not there or will not read.
fn contents(path: &Path) -> Option<[u8; 32]> {
    type Seen = HashMap<PathBuf, (u64, Option<SystemTime>, [u8; 32])>;
    static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(|| Mutex::new(HashMap::new()));
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let stat = (meta.len(), meta.modified().ok());
    let settled = stat
        .1
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age >= std::time::Duration::from_secs(2));
    if settled
        && let Some(&(len, time, hash)) = SEEN.lock().ok()?.get(path)
        && (len, time) == stat
    {
        return Some(hash);
    }
    let bytes = std::fs::read(path).ok()?;
    let hash = *blake3::hash(&bytes).as_bytes();
    if let Ok(mut seen) = SEEN.lock() {
        seen.insert(path.to_path_buf(), (stat.0, stat.1, hash));
    }
    Some(hash)
}

/// What every develop key made now is made under, beside each edit's
/// own: [`DEVELOP_RECIPE`], the learned masks' stages, the sharpen's
/// guide ([`SHARPEN_GUIDE`]), the Midtones bell's shape
/// ([`MIDTONES_SHAPE`]), the whites' shape ([`WHITES_SHAPE`]), the
/// linear gradient's ramp ([`LINEAR_RAMP`]), an aspect's framing with
/// no crop stored ([`ASPECT_FRAME`]), the crop decided at the full
/// develop's size ([`CROP_DECIDED`]), the output sharpen's radius
/// ([`OUTPUT_SHARPEN`]), the highlight fill's
/// implementation ([`HIGHLIGHT_FILL`]), the aggressive hot pixel repair
/// ([`HOT_PIXELS_AGGRESSIVE`]), how a look table is read
/// ([`LOOK_READ`]), the lens blur's op ([`LENS_BLUR`]) and the depth map
/// it reads ([`DEPTH_VERSION`]), the film's model and pack ([`FILM`]),
/// how the Negative section measures its points
/// ([`NEGATIVE_MEASURE`]) and converts ([`NEGATIVE_CONVERT`]), and where
/// its tone range is read ([`NEGATIVE_RANGE`]), the saturation table's version
/// ([`greycard_core::decode::HEADROOM`]), how a DNG is read
/// ([`greycard_core::decode::DNG_DECODE`]), how a Sony ARW is read
/// ([`greycard_core::decode::SONY_DECODE`]), how a picture file is read
/// ([`greycard_core::picture::PICTURE_DECODE`]), the lens
/// database's name as the caller gives
/// it, and the look and profile directories as they stand (each file's
/// name, length and modification time, the looks' subfolders included;
/// not their contents, which only
/// the files an edit names are read for). A store of keys made under
/// another (the index's) holds keys that may no longer be the edits'
/// own: a recipe or a mask's stages raised, a lens database fetched or
/// wiped with its cache, a look refitted or a profile replaced.
pub fn keys_made_under(lenses: Option<&str>) -> String {
    keys_made_under_in(
        crate::looks::store_dir().as_deref(),
        crate::profiles::store_dir().as_deref(),
        lenses,
    )
}

/// [`keys_made_under`] with the directories named: for the tests.
pub fn keys_made_under_in(
    looks: Option<&Path>,
    profiles: Option<&Path>,
    lenses: Option<&str>,
) -> String {
    touched();
    let mut hasher = blake3::Hasher::new();
    for dir in [looks, profiles] {
        hasher.update(b"\0dir\0");
        let Some(dir) = dir else {
            continue;
        };
        let mut files: Vec<(String, u64, u128)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok().filter(|m| m.is_file())?;
                let (len, when) = standing(&meta);
                Some((e.file_name().to_string_lossy().into_owned(), len, when))
            })
            .collect();
        files.sort();
        for (name, len, when) in files {
            hasher.update(&(name.len() as u64).to_le_bytes());
            hasher.update(name.as_bytes());
            hasher.update(&len.to_le_bytes());
            hasher.update(&when.to_le_bytes());
        }
    }
    // The looks in the look directory's subfolders. With none there the
    // answer is what it was before subfolders were read, so an index
    // made then is not settled again for nothing.
    let mut under: Vec<(String, u64, u128)> = looks
        .map(crate::looks::files_in)
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, _)| name.contains('/'))
        .filter_map(|(name, path)| {
            let (len, when) = standing(&std::fs::metadata(&path).ok()?);
            let ending = path.extension().unwrap_or_default().to_string_lossy();
            Some((format!("{name}.{ending}"), len, when))
        })
        .collect();
    under.sort();
    if !under.is_empty() {
        hasher.update(b"\0under\0");
    }
    for (name, len, when) in under {
        hasher.update(&(name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update(&len.to_le_bytes());
        hasher.update(&when.to_le_bytes());
    }
    let files = hasher.finalize();
    format!(
        "recipe {DEVELOP_RECIPE}; masks {SKY_PIPELINE} {LANDSCAPE_PIPELINE} {PART_PIPELINE} \
         {PERSON_EDGE} {OBJECT_PIPELINE} {SUBJECT_FINE}; {SHARPEN_GUIDE}; {MIDTONES_SHAPE}; {WHITES_SHAPE}; {LINEAR_RAMP}; \
         {ASPECT_FRAME}; {CROP_DECIDED}; {OUTPUT_SHARPEN}; {HIGHLIGHT_FILL}; \
         {HOT_PIXELS_AGGRESSIVE}; {LOOK_READ}; {LENS_BLUR}; {DEPTH_VERSION}; {FILM}; \
         {NEGATIVE_MEASURE}; {NEGATIVE_CONVERT}; {NEGATIVE_RANGE}; {}; {}; {}; {}; \
         lenses {lenses:?}; files {}",
        greycard_core::decode::HEADROOM,
        greycard_core::decode::DNG_DECODE,
        greycard_core::decode::SONY_DECODE,
        greycard_core::picture::PICTURE_DECODE,
        &files.to_hex()[..16]
    )
}

/// A file's length, and its modification time in nanoseconds (0 for
/// none).
fn standing(meta: &std::fs::Metadata) -> (u64, u128) {
    let when = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    (meta.len(), when)
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::look::{LookLut, LutChoice};

    fn scratch(name: &str) -> greycard_core::testing::Scratch {
        greycard_core::testing::Scratch::new(&format!("key-{name}"))
    }

    #[test]
    fn a_look_s_table_and_a_profile_are_in_the_key_by_their_contents() {
        let dir = scratch("files");
        let (looks, profiles) = (dir.join("looks"), dir.join("profiles"));
        std::fs::create_dir_all(&looks).unwrap();
        std::fs::create_dir_all(&profiles).unwrap();
        let mut edit = Edit::default();
        let plain = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        edit.look_lut = LookLut {
            enabled: true,
            lut: LutChoice::Named("Fitted".into()),
            strength: 1.0,
        };
        let missing = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        assert_ne!(plain, missing, "the name is in the edit");
        let table = looks.join("Fitted.cube");
        std::fs::write(&table, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        let fitted = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        assert_ne!(fitted, missing, "a table there is not a table missing");
        assert_eq!(
            develop_key_in(&edit, Some(&looks), Some(&profiles), None),
            fitted
        );
        // A refit: other contents, and the length moved too, so the
        // kept hash is not taken.
        std::fs::write(&table, "LUT_3D_SIZE 2\n0 0 0.5\n").unwrap();
        let refit = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        assert_ne!(refit, fitted, "a refit is another picture");
        // Switched off, the table is not read: it going is no change.
        let mut off = edit.clone();
        off.look_lut.enabled = false;
        let key_off = develop_key_in(&off, Some(&looks), Some(&profiles), None);
        assert_ne!(key_off, refit);
        assert_eq!(key_off, develop_key_in(&off, None, Some(&profiles), None));
        // The variant for another curve is read when the edit is under
        // that curve, and only then.
        assert_eq!(edit.display_curve, greycard_edit::DisplayCurve::Channels);
        std::fs::write(looks.join("Fitted.agx.cube"), "LUT_3D_SIZE 2\n1 1 1\n").unwrap();
        assert_eq!(
            develop_key_in(&edit, Some(&looks), Some(&profiles), None),
            refit
        );

        edit.camera.profile = ProfileChoice::Named("Body".into());
        let without = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        std::fs::write(profiles.join("Body.dcp"), b"one").unwrap();
        let with = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        assert_ne!(with, without);
        std::fs::write(profiles.join("Body.dcp"), b"two").unwrap();
        let body = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        assert_ne!(body, with);

        // A lens profile picked by hand, likewise.
        edit.lens.chosen = LensChoice::Lcp("Lens.lcp".into());
        let without = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        assert_ne!(without, body, "the choice is in the edit");
        std::fs::write(profiles.join("Lens.lcp"), b"one").unwrap();
        let with = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        assert_ne!(with, without);
        std::fs::write(profiles.join("Lens.lcp"), b"three").unwrap();
        assert_ne!(
            develop_key_in(&edit, Some(&looks), Some(&profiles), None),
            with
        );
        // One in a maker's folder, as Adobe's tree keeps them: read by
        // its path under the directory, so it moves the key too.
        edit.lens.chosen = LensChoice::Lcp("Canon/Lens.lcp".into());
        let without = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        std::fs::create_dir_all(profiles.join("Canon")).unwrap();
        std::fs::write(profiles.join("Canon").join("Lens.lcp"), b"one").unwrap();
        let with = develop_key_in(&edit, Some(&looks), Some(&profiles), None);
        assert_ne!(with, without, "the file appearing is another picture");
        std::fs::write(profiles.join("Canon").join("Lens.lcp"), b"two").unwrap();
        assert_ne!(
            develop_key_in(&edit, Some(&looks), Some(&profiles), None),
            with,
            "the file changing is another picture"
        );
    }

    /// The key with nothing looked at: the one last read for the same
    /// names, whichever edit read them, until it is forgotten; none for a
    /// look not read yet; and an edit that names nothing always has one.
    #[test]
    fn a_kept_key_is_the_one_last_read_and_reads_nothing() {
        let dir = scratch("kept");
        let looks = dir.join("looks");
        std::fs::create_dir_all(&looks).unwrap();
        std::fs::write(looks.join("Fitted.cube"), "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        let mut edit = Edit::default();
        let kept = |e: &Edit| develop_key_kept(e, Some(&looks), None, None);
        let read = |e: &Edit| develop_key_in(e, Some(&looks), None, None);
        assert_eq!(kept(&edit), Some(read(&edit)));
        edit.look_lut = LookLut {
            enabled: true,
            lut: LutChoice::Named("Fitted".into()),
            strength: 1.0,
        };
        assert_eq!(kept(&edit), None, "not read yet");
        let was = read(&edit);
        let touches = crate::disk::touches_here();
        assert_eq!(kept(&edit), Some(was));
        let mut other = edit.clone();
        other.light.exposure = 1.0;
        let brighter = kept(&other).expect("the same look");
        assert_eq!(crate::disk::touches_here(), touches, "nothing looked at");
        assert_eq!(brighter, read(&other));
        // Replaced: as last read until a read or the word that it moved.
        std::fs::write(looks.join("Fitted.cube"), "LUT_3D_SIZE 2\n0 0 0.5\n").unwrap();
        assert_eq!(kept(&edit), Some(was));
        let now = read(&edit);
        assert_ne!(now, was);
        assert_eq!(kept(&edit), Some(now));
        forget_kept(Some(&looks), None);
        assert_eq!(kept(&edit), None);
    }

    /// What a store of keys was made under moves with a refit of any
    /// look (its length, or its time alone), with the lens database's
    /// name (a fetch, or the cache it lives in wiped), and names the
    /// recipe, so a raise of it is another; and it stands while nothing
    /// moves.
    #[test]
    fn what_the_keys_are_made_under_moves_with_a_refit_the_lenses_and_the_recipe() {
        let dir = scratch("made-under");
        let (looks, profiles) = (dir.join("looks"), dir.join("profiles"));
        std::fs::create_dir_all(&looks).unwrap();
        std::fs::create_dir_all(&profiles).unwrap();
        let table = looks.join("Fitted.cube");
        std::fs::write(&table, "LUT_3D_SIZE 2\n").unwrap();
        let under = |lenses| keys_made_under_in(Some(&looks), Some(&profiles), lenses);
        let first = under(Some("lensfun 1"));
        assert!(
            first.starts_with(&format!("recipe {DEVELOP_RECIPE};")),
            "{first}"
        );
        // Each part some edits alone take into their key: raised, the
        // index's keys are settled again (`settle_develop_keys`).
        for part in [
            SHARPEN_GUIDE,
            MIDTONES_SHAPE,
            WHITES_SHAPE,
            LINEAR_RAMP,
            ASPECT_FRAME,
            CROP_DECIDED,
            OUTPUT_SHARPEN,
            HIGHLIGHT_FILL,
            HOT_PIXELS_AGGRESSIVE,
            LOOK_READ,
            LENS_BLUR,
            DEPTH_VERSION,
            FILM,
            NEGATIVE_MEASURE,
            NEGATIVE_CONVERT,
            NEGATIVE_RANGE,
            greycard_core::decode::HEADROOM,
            greycard_core::decode::DNG_DECODE,
            greycard_core::decode::SONY_DECODE,
            greycard_core::picture::PICTURE_DECODE,
        ] {
            assert!(first.contains(&format!("; {part};")), "{part}: {first}");
        }
        assert_eq!(under(Some("lensfun 1")), first, "nothing moved");
        assert_ne!(under(None), first, "the lens database's cache wiped");
        assert_ne!(under(Some("lensfun 2")), first, "another database");
        // A refit of the same length: its time alone moves.
        let file = std::fs::File::options().write(true).open(&table).unwrap();
        file.set_modified(SystemTime::now() + std::time::Duration::from_secs(5))
            .unwrap();
        drop(file);
        let refit = under(Some("lensfun 1"));
        assert_ne!(refit, first, "a refit");
        std::fs::write(profiles.join("Body.dcp"), b"one").unwrap();
        let profiled = under(Some("lensfun 1"));
        assert_ne!(profiled, refit, "a profile added");
        // A look in a subfolder is one of them, added and refitted; a
        // folder with none in it changes nothing.
        std::fs::create_dir_all(looks.join("Film").join("Empty")).unwrap();
        std::fs::write(looks.join("Film").join("notes.txt"), "x").unwrap();
        assert_eq!(under(Some("lensfun 1")), profiled, "no look added");
        let table = looks.join("Film").join("Fitted.cube");
        std::fs::write(&table, "LUT_3D_SIZE 2\n").unwrap();
        let added = under(Some("lensfun 1"));
        assert_ne!(added, profiled, "a look added in a folder");
        let file = std::fs::File::options().write(true).open(&table).unwrap();
        file.set_modified(SystemTime::now() + std::time::Duration::from_secs(5))
            .unwrap();
        drop(file);
        assert_ne!(under(Some("lensfun 1")), added, "a refit in a folder");
        assert_ne!(
            keys_made_under_in(None, None, None),
            keys_made_under_in(Some(&looks), None, None),
            "a directory that is there with a file in it is not none"
        );
    }
}
