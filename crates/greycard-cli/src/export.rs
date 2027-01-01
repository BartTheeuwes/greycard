//! `greycard export`: frames written as the editor writes them, each
//! under its sidecar's edit, through the engine's export with no
//! window (`greycard_engine::headless`), the sheet and the presets
//! read from the editor's settings.

use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use greycard_core::output::OnExists;
use greycard_edit::{DisplayCurve, preset};
use greycard_engine::headless::{Overrides, Request, plan, run};
use greycard_engine::settings::Shared;

#[derive(Args)]
pub(crate) struct ExportArgs {
    /// The frames, then where they go. The frames: a raw, JPEG, PNG or
    /// TIFF, several, or a folder of them; a folder alone exports the
    /// frame last open in it (else its first), with --also the rows
    /// named, with --all every frame. Where they go: the file to
    /// write, or the folder a set goes into (one that is there, or a
    /// path ending in a separator)
    #[arg(required = true, value_name = "PATH")]
    paths: Vec<PathBuf>,
    /// Every frame of the folder named, in its order (with several
    /// paths, every frame of each folder among them)
    #[arg(long, conflicts_with = "also")]
    all: bool,
    /// With a folder: these rows of it as well (from 0, comma-separated)
    #[arg(long, value_name = "ROWS", value_delimiter = ',')]
    also: Vec<usize>,
    /// Lay this develop preset (by name, or a preset file's path) over
    /// the frame's edit first, as a step in its history
    #[arg(long, value_name = "NAME")]
    preset: Option<String>,
    /// Fill the export sheet from this export preset, by name; the
    /// output's extension still names the format
    #[arg(long, value_name = "NAME")]
    export_preset: Option<String>,
    /// The long edge in pixels, over the sheet's size; never enlarges
    #[arg(long, value_name = "PX")]
    long_edge: Option<u32>,
    /// What a file there already gets: increment, overwrite,
    /// overwrite-if-changed, or skip; without it, the sheet's choice
    #[arg(long, value_name = "WHAT", value_parser = crate::common::export_on_exists_named)]
    on_exists: Option<OnExists>,
    /// Export this version of each frame, by its name, rather than the
    /// file's own edit; with --all, a folder's frames without it are
    /// left out, and the run exits 2
    #[arg(long, value_name = "NAME")]
    version_name: Option<String>,
    /// Only the frames that pass this filter, written as in the filter
    /// bar and quoted as one argument: 'flag:pick rating>=3'. The
    /// terms a frame's sidecar answers: rating, flag, label, name,
    /// keyword, kind, and plain words. On a folder, with --all
    #[arg(long, value_name = "TERMS")]
    filter: Option<String>,
    /// Exposure in stops, over the edit's, for this run alone; 0
    /// resets it
    #[arg(long, value_name = "EV", allow_negative_numbers = true)]
    exposure: Option<f32>,
    /// White balance at this temperature, over the edit's, for this
    /// run alone
    #[arg(long, value_name = "K")]
    develop_temperature: Option<f32>,
    /// AgX as the display curve, over the edit's, for this run alone
    #[arg(long)]
    agx: bool,
    /// Neither read nor write sidecars
    #[arg(long)]
    no_sidecars: bool,
    /// Write sidecars under a hidden `.greycard` folder rather than
    /// beside the frame, over the editor's setting
    #[arg(long)]
    sidecar_folder: bool,
    /// Write an `.xmp` with each sidecar, over the editor's setting
    #[arg(long)]
    xmp_sidecars: bool,
    /// The author each file names, over the frame's own, the editor's
    /// setting, and the camera's
    #[arg(long, value_name = "NAME")]
    author: Option<String>,
    /// The copyright notice each file carries, over the frame's own, the
    /// editor's setting, and the camera's
    #[arg(long, value_name = "TEXT")]
    copyright: Option<String>,
    /// Develop on the CPU alone, without the GPU the editor would use:
    /// the same pixels on every machine
    #[arg(long)]
    cpu: bool,
}

impl ExportArgs {
    /// What the engine is asked to write.
    fn request(mut self) -> Result<Request> {
        anyhow::ensure!(
            self.paths.len() >= 2,
            "give the frames, then the file or folder they go to"
        );
        let target = self.paths.pop().expect("two paths at least");
        Ok(Request {
            paths: self.paths,
            target,
            also: self.also,
            all: self.all,
            preset: self.preset,
            export_preset: self.export_preset,
            long_edge: self.long_edge,
            on_exists: self.on_exists,
            version_name: self.version_name,
            filter: self.filter,
            overrides: Overrides {
                temperature: self.develop_temperature,
                exposure: self.exposure,
                display_curve: self.agx.then_some(DisplayCurve::Agx),
            },
            no_sidecars: self.no_sidecars,
            sidecar_folder: self.sidecar_folder,
            xmp_sidecars: self.xmp_sidecars,
            author: self.author,
            copyright: self.copyright,
        })
    }
}

/// The export, to its exit code: 0 for every frame written as its edit
/// asks, 2 for every frame written but some without something the edit
/// names that this machine has not got or some of a folder's frames
/// left out without the version named, an error (1) for a frame not
/// written or a run that could not begin.
///
/// A run that began ends the process here, as the editor's `--export`
/// does: its worker, stopped, may still be in a job, and the C library's
/// exit would take the GPU's driver down under it.
pub(crate) fn export(args: ExportArgs) -> Result<u8> {
    let presets = preset::Store::user();
    let cpu = args.cpu;
    let plan = plan(
        &args.request()?,
        &Shared::load(),
        presets.as_ref(),
        greycard_library::Library::user_path(),
    )?;
    let finished = run(plan, lent(cpu));
    // The line a script wants, whichever way it went.
    eprintln!("{}", finished.line);
    greycard_ai::runtime::end(finished.code())
}

/// The context the run's device stages go on: none under
/// `--cpu`, else one of our own where the machine has a GPU, a
/// software adapter taken only when asked for by hand, as the editor
/// takes one.
fn lent(cpu: bool) -> greycard_engine::headless::Lent {
    if cpu {
        return Err("--cpu".into());
    }
    let asked = greycard_gpu::asked_by_hand(|name| std::env::var_os(name));
    greycard_gpu::Context::for_export(asked).map_err(|d| d.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    /// Set in the process [`an_export_ends_its_own_process`] is run in, to
    /// the folder it writes in.
    #[cfg(unix)]
    const EXPORT_IN: &str = "GREYCARD_TEST_EXPORT_IN";

    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        args: ExportArgs,
    }

    fn request(args: &[&str]) -> Request {
        let mut all = vec!["export"];
        all.extend_from_slice(args);
        Line::try_parse_from(all).unwrap().args.request().unwrap()
    }

    /// `--exposure` given is the override, 0 and below included, as
    /// the editor's `--export` reads it; absent, the edit's own.
    #[test]
    fn a_given_exposure_is_the_override_and_zero_resets_it() {
        let ev = |args: &[&str]| request(args).overrides.exposure;
        assert_eq!(ev(&["a.CR3", "out.jpg"]), None);
        assert_eq!(ev(&["a.CR3", "out.jpg", "--exposure", "0"]), Some(0.0));
        assert_eq!(ev(&["a.CR3", "--exposure", "-1", "out.jpg"]), Some(-1.0));
        let req = request(&["a.CR3", "b.CR3", "out/"]);
        assert_eq!(req.paths, [PathBuf::from("a.CR3"), PathBuf::from("b.CR3")]);
        assert_eq!(req.target, PathBuf::from("out/"));
        let cpu = |args: &[&str]| {
            let mut all = vec!["export"];
            all.extend_from_slice(args);
            Line::try_parse_from(all).unwrap().args.cpu
        };
        assert!(!cpu(&["a.CR3", "out.jpg"]));
        assert!(cpu(&["a.CR3", "out.jpg", "--cpu"]));
        assert!(
            Line::try_parse_from(["export", "a.CR3"])
                .unwrap()
                .args
                .request()
                .is_err()
        );
    }

    /// `--author` and `--copyright` reach the request as given, a blank
    /// one too; absent, none, and the settings' stand.
    #[test]
    fn the_author_and_copyright_flags_reach_the_request() {
        let req = request(&["a.CR3", "out.jpg"]);
        assert_eq!((req.author, req.copyright), (None, None));
        let req = request(&[
            "a.CR3",
            "out.jpg",
            "--author",
            "Zoë Ångström",
            "--copyright=",
        ]);
        assert_eq!(req.author.as_deref(), Some("Zoë Ångström"));
        assert_eq!(req.copyright.as_deref(), Some(""));
    }

    #[test]
    fn overwrite_if_changed_is_accepted_by_export_and_refused_by_other_commands() {
        let req = request(&["a.CR3", "out.jpg", "--on-exists", "overwrite-if-changed"]);
        assert_eq!(req.on_exists, Some(OnExists::OverwriteIfChanged));
        assert!(crate::common::on_exists_named("overwrite-if-changed").is_err());
        assert!(crate::common::on_exists_named("overwrite if changed").is_err());
        assert_eq!(
            crate::common::on_exists_named("overwrite").ok(),
            Some(OnExists::Overwrite)
        );
    }

    /// Not a test of its own: an export of one small frame to `to`, in
    /// the process [`an_export_runs_no_exit_handler`] starts. An exit
    /// handler, as the GPU's driver has, says it ran.
    #[cfg(unix)]
    #[test]
    #[ignore = "ends its process; run by the test beside it"]
    fn an_export_ends_its_own_process() {
        unsafe extern "C" {
            fn atexit(handler: extern "C" fn()) -> std::ffi::c_int;
        }
        extern "C" fn at_the_exit() {
            eprintln!("EXPORT exit handlers ran");
        }
        let Some(dir) = std::env::var_os(EXPORT_IN).map(std::path::PathBuf::from) else {
            return;
        };
        let frame = dir.join("frame.dng");
        greycard_engine::testing::linear_dng(&frame, 64, 48, "Test", "Cam");
        // SAFETY: the C library's own, given a plain function.
        assert_eq!(unsafe { atexit(at_the_exit) }, 0);
        let line = Line::try_parse_from([
            "export".as_ref(),
            frame.as_os_str(),
            dir.join("out.jpg").as_os_str(),
            "--cpu".as_ref(),
            "--no-sidecars".as_ref(),
        ])
        .unwrap();
        let code = super::export(line.args);
        println!("EXPORT returned {code:?}");
        std::process::exit(0);
    }

    /// An export's process ends with no exit handler run, its file and
    /// its line written: the C library's exit would take the GPU's driver
    /// down under a worker still in a job.
    #[cfg(unix)]
    #[test]
    fn an_export_runs_no_exit_handler() {
        let dir = greycard_engine::testing::scratch_dir("cli-export-end");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "export::tests::an_export_ends_its_own_process",
                "--exact",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(EXPORT_IN, dir.as_os_str())
            .output()
            .expect("the export runs");
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(0), "{said}\n{err}");
        assert!(dir.join("out.jpg").is_file(), "{said}\n{err}");
        assert!(err.contains("exported "), "its line: {err}");
        assert!(!said.contains("EXPORT returned"), "{said}");
        assert!(!err.contains("EXPORT exit handlers ran"), "{err}");
    }
}
