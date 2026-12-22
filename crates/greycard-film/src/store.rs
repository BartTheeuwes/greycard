//! Where a pack lives and what it must hold: the registry entry that
//! pins every file by size and SHA-256, where each file is fetched
//! from, and the store directory the files are kept in. Nothing here
//! downloads: the engine fetches a pack when the user asks, through
//! the models' downloader.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::pack::{self, Pack};

/// One file of a pack, at its path in upstream's data directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackFile {
    pub path: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub license: FileLicense,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct License {
    pub name: &'static str,
    pub url: &'static str,
}

/// What a file of a pack may be used under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileLicense {
    /// A license its author states for it.
    Known(License),
    /// No statement of the file's own: it sits in the source
    /// repository with no terms of its own, so it is under the
    /// repository's license. Kept apart from [`FileLicense::Known`] so
    /// whatever shows a license can say whose statement it is.
    Repository(License),
    /// Upstream states none for the file, and we have asked its author.
    /// Not a guess at one: a pack with such a file is not offered
    /// ([`PackEntry::offerable`]).
    Unstated,
}

impl FileLicense {
    /// The license, stated for the file or the repository's; none
    /// while unstated.
    pub fn license(&self) -> Option<License> {
        match *self {
            FileLicense::Known(l) | FileLicense::Repository(l) => Some(l),
            FileLicense::Unstated => None,
        }
    }
}

/// The profiles' license, as upstream's SPEKTRAFILM_LICENSE.txt states
/// it, which the license file itself is under too.
pub const CC_BY_SA_4: FileLicense = FileLicense::Known(License {
    name: "CC BY-SA 4.0",
    url: "https://creativecommons.org/licenses/by-sa/4.0/",
});

/// spektrafilm's repository's license, for the files in it that state
/// none of their own: the spectral upsampling table, the lamp's heat
/// filter curve, and the neutral print filters (the owner's reading,
/// 2026-12-13: they sit in that repository with no separate terms).
pub const SPEKTRAFILM_REPOSITORY: FileLicense = FileLicense::Repository(License {
    name: "GPL-3.0-or-later",
    url: "https://github.com/andreavolpato/spektrafilm/blob/3bb2c2d2801ff68b92019cf1dbcbb133d60832bc/LICENSE",
});

/// A file upstream states no license for, asked of the author.
pub const UNSTATED: FileLicense = FileLicense::Unstated;

/// Where a pack's files are published: a repository at one commit, the
/// files at their paths under `dir` in it, fetched raw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upstream {
    /// The base of the repository's raw files, before the commit.
    pub raw: &'static str,
    /// A whole commit hash, never a branch, so what a release fetches
    /// cannot move under it.
    pub commit: &'static str,
    /// The data directory in the repository.
    pub dir: &'static str,
}

/// A pack this build knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackEntry {
    /// Stable, also the store directory: changes when the files do.
    pub id: &'static str,
    /// The data's name and author, for a listing.
    pub name: &'static str,
    /// Who made the data and where it was published.
    pub source: &'static str,
    /// Where the files are published, by their paths below its data
    /// directory; none for a pack that is not fetched.
    pub upstream: Option<Upstream>,
    /// A mirror of ours to fetch from instead, by the files' paths
    /// below it; none, and the files come from upstream.
    pub mirror: Option<&'static str>,
    pub files: &'static [PackFile],
}

impl PackEntry {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// The files whose license is [`FileLicense::Unstated`].
    pub fn unstated(&self) -> impl Iterator<Item = &PackFile> {
        self.files
            .iter()
            .filter(|f| f.license == FileLicense::Unstated)
    }

    /// Whether every file's license is known, so a fetch may offer the
    /// pack. Not while any file is unstated, nor with nowhere to fetch
    /// it from.
    pub fn offerable(&self) -> bool {
        self.unstated().next().is_none() && (self.upstream.is_some() || self.mirror.is_some())
    }

    /// Where `file` is fetched from: the mirror's, or upstream's raw
    /// file at the pinned commit.
    pub fn url(&self, file: &PackFile) -> Option<String> {
        if let Some(mirror) = self.mirror {
            return Some(format!("{}/{}", mirror.trim_end_matches('/'), file.path));
        }
        self.upstream
            .map(|u| format!("{}/{}/{}/{}", u.raw, u.commit, u.dir, file.path))
    }

    /// The license of the profiles, and the one the other files are
    /// under, for a listing: each with whether it is the repository's
    /// rather than stated for the files. None for either while any of
    /// its files is unstated or they disagree.
    pub fn licenses(&self) -> (Option<FileLicense>, Option<FileLicense>) {
        let one = |profiles: bool| {
            let mut of = self.files.iter().filter(|f| {
                (f.path.starts_with("profiles/") || f.path.starts_with("presets/")) == profiles
                    && f.path != pack::layout::LICENSE
            });
            let first = of.next()?.license;
            (first != FileLicense::Unstated && of.all(|f| f.license == first)).then_some(first)
        };
        (one(true), one(false))
    }

    /// The note kept beside the files: what they are, where they came
    /// from, and each one's license, saying which is the repository's.
    pub fn license_note(&self) -> String {
        let mut out = format!("{}\n\nSource: {}\n\nFiles:\n", self.name, self.source);
        for f in self.files {
            let lic = match f.license {
                FileLicense::Known(l) => format!("{} <{}>", l.name, l.url),
                FileLicense::Repository(l) => {
                    format!(
                        "no license of its own; the repository's, {} <{}>",
                        l.name, l.url
                    )
                }
                FileLicense::Unstated => "unstated".into(),
            };
            out.push_str(&format!(
                "  {} ({} bytes, sha256 {})\n    {lic}\n",
                f.path, f.bytes, f.sha256
            ));
            if let Some(url) = self.url(f) {
                out.push_str(&format!("    from {url}\n"));
            }
        }
        out.push_str(
            "\nDownloaded by greycard when asked, unmodified. greycard does not redistribute these files.\n",
        );
        out
    }

    /// The pack id [`Pack::id`] gives for exactly these files.
    pub fn pack_id(&self) -> String {
        let hashes: BTreeMap<String, String> = self
            .model_files()
            .map(|f| (f.path.to_string(), f.sha256.to_string()))
            .collect();
        pack::pack_id(&hashes)
    }

    /// Whether `pack` holds every file this entry pins, each at its
    /// hash: the entry was read into it.
    pub fn is_in(&self, pack: &Pack) -> bool {
        self.model_files()
            .all(|f| pack.hashes.get(f.path).is_some_and(|h| h == f.sha256))
    }

    /// The files [`Pack::open`] reads: all but the license.
    fn model_files(&self) -> impl Iterator<Item = &PackFile> {
        self.files
            .iter()
            .filter(|f| f.path != pack::layout::LICENSE)
    }
}

/// spektrafilm's data, unmodified, as upstream's repository holds it
/// at commit 3bb2c2d (2026-06-07; its pyproject says 0.3.4): 20 color
/// films and 8 print stocks, the neutral print filters, the KG3 curve,
/// the spectral upsampling table, and the license, which the store
/// keeps beside them unchanged. Its profiles equal darktable's 0.3.3
/// pack's; its neutral filters do not quite (up to a few tenths of a
/// CC), so a mirror of the v0.3.3 tag would change this list.
pub const SPEKTRAFILM: PackEntry = PackEntry {
    id: "spektrafilm-3bb2c2d",
    name: "spektrafilm (Andrea Volpato)",
    source: "spektrafilm by Andrea Volpato, https://github.com/andreavolpato/spektrafilm (src/spektrafilm/data at 3bb2c2d)",
    upstream: Some(Upstream {
        raw: "https://raw.githubusercontent.com/andreavolpato/spektrafilm",
        commit: "3bb2c2d2801ff68b92019cf1dbcbb133d60832bc",
        dir: "src/spektrafilm/data",
    }),
    mirror: None,
    files: &[
        PackFile {
            path: "license/SPEKTRAFILM_LICENSE.txt",
            bytes: 23_677,
            sha256: "76d629501783ae52e8d63aee1e054c1e1a9713b9fe7d36fb306e25b1d14b24e9",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "filters/neutral_print_filters.json",
            bytes: 22_195,
            sha256: "8bbf8d8db76aecdc9e94bc0b1e31f3329553eeda56d210ab36294fa5e4bf3b13",
            license: SPEKTRAFILM_REPOSITORY,
        },
        PackFile {
            path: "filters/heat_absorbing/schott/KG3.csv",
            bytes: 5_609,
            sha256: "7654aa57fa8e42ae280e8d679ae9ebf8cef48ed5cbe6c2ab43eba1c6608f3d1f",
            license: SPEKTRAFILM_REPOSITORY,
        },
        PackFile {
            path: "luts/spectral_upsampling/irradiance_xy_tc.npy",
            bytes: 5_972_096,
            sha256: "52f90c724811f5fab80769f8548bf24d08a521eb09e65ab6e016893258d2a783",
            license: SPEKTRAFILM_REPOSITORY,
        },
        PackFile {
            path: "profiles/fujifilm_c200.json",
            bytes: 206_785,
            sha256: "30db07d88090aadc62e03d18c2c51f67a20a1673390c69f99933b7ed5406d2c8",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_crystal_archive_typeii.json",
            bytes: 206_097,
            sha256: "0db98e5b8e2ed5248696e62bc39b7f21459a8812d64049b1275d7be995af873b",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_pro_400h.json",
            bytes: 207_090,
            sha256: "da1be731ab79fb5535c43042494fa7298c942179abb68270b928aa012c629b31",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_provia_100f.json",
            bytes: 209_348,
            sha256: "f061f7aa55e3fefe1c89ee2edb8555a2d44fe8167d02f663c787067d131137b6",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_velvia_100.json",
            bytes: 209_162,
            sha256: "af696fa9662e0483cb9428d2939675044f2016fc3fad760b50a20a0a586fc04b",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_xtra_400.json",
            bytes: 206_953,
            sha256: "5f2a3642c7c8db5e750d7366c34b47d24b89ad78d2abe41da4b5282fd4286e58",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_2383.json",
            bytes: 206_043,
            sha256: "eb7fdfa3b75a909bf5c400802f7401160c8017ed1ac3e8e0d1c8448d56fbe184",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_2393.json",
            bytes: 206_000,
            sha256: "b564aece5e9fe43a5c7878d661a8c260c9f73a647a55899596c78487c79678dc",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ektachrome_100.json",
            bytes: 208_738,
            sha256: "ef194fd80c60a1ac42bbbf1df458b4d047fc07bc17eebce674bb3bcba2ccf62a",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ektacolor_edge.json",
            bytes: 205_422,
            sha256: "5db23694d478c35cc0f96d42f94da79e552b2f8eb0853767449a24ac0f0f890e",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ektar_100.json",
            bytes: 207_128,
            sha256: "60acbd46c75005771569eafb97f534a4495e9d4e1e9c1e419b90cea2676ec7cf",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_endura_premier.json",
            bytes: 205_653,
            sha256: "fd37807d61eb730cda54e85d36640e35a0f8da58666bfc6aa83db888b2e364c2",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_gold_200.json",
            bytes: 206_865,
            sha256: "aa8a0c1c7851fface3752f968cdf6c6d74a26fc9756a4460d3155d2382506b7c",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_kodachrome_64.json",
            bytes: 208_570,
            sha256: "f88ede487219cf75090ed6663af6923c595707b3c48819f2ccf27122130e921d",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_160.json",
            bytes: 207_062,
            sha256: "1bc9b65a6940f3a4381e8d14d0ac43594aff9495051992ce4d7408e761549992",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_400.json",
            bytes: 207_169,
            sha256: "b5cdc73dbec8f462f488bca70bedf23fd13ce79969c0457e8ac2a2565d92bf5d",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_800.json",
            bytes: 206_916,
            sha256: "5b0c6e861c6273a2ecdf552525e80738037918e650a0dc206e095acfd02f8b43",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_800_push1.json",
            bytes: 207_154,
            sha256: "dac9cbcd2442442d9dee90bd2d6a28dcc4b996635dcac0b44ac8ecd32c4b3a4f",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_800_push2.json",
            bytes: 207_128,
            sha256: "5ee01e4a00c157721738314313a43b46fcd5dae62ed3a7e4730f9054b66f6282",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_endura.json",
            bytes: 205_481,
            sha256: "e3bb6069e02d088d8080d38ce28035816038f62786e2aff9176bf4aeeb4820a0",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_supra_endura.json",
            bytes: 205_758,
            sha256: "3a0928013effbb33e81acd01db426937faa3a12021a267c54b4d96e916286bd6",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ultra_endura.json",
            bytes: 205_794,
            sha256: "319fa2514e9a6809fd09ce587c4f714effc035e7f9ebaeb3b55d9bc1b52c2a72",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ultramax_400.json",
            bytes: 206_958,
            sha256: "248b78bdcc4fdbe864e30f193f900059ecd98cbdb276c88ad8f6f5b520137901",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_verita_200d.json",
            bytes: 206_939,
            sha256: "5d71a3f544721a71cfa0b0671ce1b5eda6dc1e6a09273810793d4bc821b272fc",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_vision3_200t.json",
            bytes: 207_307,
            sha256: "4a28f049fd6bad67be98efdb058b413c6b3c022e2932b357b346d902c4c393c8",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_vision3_250d.json",
            bytes: 207_058,
            sha256: "9ab85c8627c0533beb925b747e441e93beabe9e98c2429695b0a53866b56fcc7",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_vision3_500t.json",
            bytes: 206_966,
            sha256: "d7beca68bf16db88dbb7373fd13a6a1150a57a911a54bb0309a760a6f9883329",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_vision3_50d.json",
            bytes: 207_089,
            sha256: "fd426abc9de911682080db222020978dee4e8df7ca939bfcd5c9d0f6df249fa1",
            license: CC_BY_SA_4,
        },
    ],
};

/// darktable's three black and white profiles, unmodified, as its
/// darktable-spektrafilm repository holds them at commit b15cfe1 (its
/// pack 0.3.3): Double-X 5222, print film 2302, and Tri-X Reversal
/// 7266, by Andrea Volpato, CC BY-SA 4.0 as the repository's LICENSE
/// states. Profiles alone, read into [`SPEKTRAFILM`]'s pack
/// ([`Store::load_with_couplers`]). The repository's LICENSE is not fetched: we
/// have no copy to pin it from, so the note beside the files names the
/// license and links it, in our own words.
pub const SPEKTRAFILM_BW: PackEntry = PackEntry {
    id: "darktable-spektrafilm-b15cfe1",
    name: "spektrafilm black and white profiles (Andrea Volpato, via darktable)",
    source: "Andrea Volpato's black and white profiles from darktable-spektrafilm, https://github.com/darktable-org/darktable-spektrafilm (packs/0.3.3 at b15cfe1), under its LICENSE, https://github.com/darktable-org/darktable-spektrafilm/blob/b15cfe18fb35ec15084f78c986b0ebc730338e6e/LICENSE",
    upstream: Some(Upstream {
        raw: "https://raw.githubusercontent.com/darktable-org/darktable-spektrafilm",
        commit: "b15cfe18fb35ec15084f78c986b0ebc730338e6e",
        dir: "packs/0.3.3",
    }),
    mirror: None,
    files: &[
        PackFile {
            path: "profiles/kodak_2302.json",
            bytes: 135_641,
            sha256: "fdb9f61dd85f5777a53c8d814723a056e318e5e50078b12e5fcb4d01b27a05f4",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_doublex.json",
            bytes: 135_754,
            sha256: "63bb493885e1d00dfe717166ffcca316fa462d875c6909fdc0573212debeb5d2",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_trix.json",
            bytes: 54_287,
            sha256: "cc7c388a8772705b3d44ac5cecaff4b5b54e0c74d4522142e5ac412751482422",
            license: CC_BY_SA_4,
        },
    ],
};

/// Per-stock DIR-coupler gamma presets (`presets/couplers.toml`) from
/// Negs (`spektrafilm` `experimental` `28bf883` base tables plus the
/// anti-folding entries for the ported slides), pinned at one commit of
/// `noahhaasis/negs`, fetched unmodified as required base film data
/// alongside [`SPEKTRAFILM`] ([`Store::load_with_couplers`]). Only
/// [`NEGS`]'s color slides take them ([`Pack::preset_stocks`]); every
/// other stock keeps `spektrafilm` `main`'s gammas. CC BY-SA 4.0.
pub const COUPLERS: PackEntry = PackEntry {
    id: "negs-couplers-980849c",
    name: "DIR coupler presets (spektrafilm / Negs)",
    source: "presets/couplers.toml from Negs, https://github.com/noahhaasis/negs (data/ at 980849c), adapted from spektrafilm by Andrea Volpato (experimental 28bf883) with ported-slide entries, under CC BY-SA 4.0 (https://github.com/noahhaasis/negs/blob/980849c9d5b6ddcde4f85db2f0877c46f1576857/data/SPEKTRAFILM_LICENSE.txt)",
    upstream: Some(Upstream {
        raw: "https://raw.githubusercontent.com/noahhaasis/negs",
        commit: "980849c9d5b6ddcde4f85db2f0877c46f1576857",
        dir: "data",
    }),
    mirror: None,
    files: &[PackFile {
        path: "presets/couplers.toml",
        bytes: 7_561,
        sha256: "43c6b9ca12e7cbd9f49bb33ecbaf0ed6c4ebf80327387c2deaebb1d25d40cc54",
        license: CC_BY_SA_4,
    }],
};

/// Additional black and white and slide profiles from Negs (profiles
/// adapted from Fotufilm by MUAStudio Inc. and datasheet-derived
/// profiles prepared by Negs), pinned at one commit of
/// `noahhaasis/negs`, fetched unmodified with the film data and read into
/// [`SPEKTRAFILM`]'s pack ([`Store::load_with_couplers`]). Every file
/// is CC BY-SA 4.0, as each file's `metadata.license` and the
/// repository's `data/FOTUFILM_LICENSE.txt` and
/// `data/SPEKTRAFILM_LICENSE.txt` state.
pub const NEGS: PackEntry = PackEntry {
    id: "negs-bw-slides-980849c",
    name: "Negs film profiles (Negs, Fotufilm / MUAStudio, Andrea Volpato)",
    source: "Additional black and white and slide profiles from Negs, https://github.com/noahhaasis/negs (data/ at 980849c), including profiles adapted from Fotufilm by MUAStudio Inc. (https://fotufilm.com) and datasheet profiles in spektrafilm's format, under CC BY-SA 4.0 (https://github.com/noahhaasis/negs/blob/980849c9d5b6ddcde4f85db2f0877c46f1576857/data/FOTUFILM_LICENSE.txt and data/SPEKTRAFILM_LICENSE.txt)",
    upstream: Some(Upstream {
        raw: "https://raw.githubusercontent.com/noahhaasis/negs",
        commit: "980849c9d5b6ddcde4f85db2f0877c46f1576857",
        dir: "data",
    }),
    mirror: None,
    files: &[
        PackFile {
            path: "profiles/agfa_agfachrome_100.json",
            bytes: 73_040,
            sha256: "9b29e7dd61afac4a944737ec84d26d70698ecf614808acc6e32d0ba8289b3212",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/agfa_agfachrome_200.json",
            bytes: 72_510,
            sha256: "2926532e96a8c4b382ae9f3e591e4ff5b4a234b8ed492881a2b6b60147c92624",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/agfa_agfachrome_50.json",
            bytes: 72_831,
            sha256: "b38579c6f39a43d9291f661ca6dff250567e6e0dea2a68ad82ff22d98a584e43",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_64t_type_ii.json",
            bytes: 160_221,
            sha256: "ff4272b4a9dccc5fa3dba011ea307257e3a916e5d4c8f1bed5500ca3522ad308",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_acros_100_ii.json",
            bytes: 86_422,
            sha256: "15fbc8294c13677fc861526e9f17e4bfdc85a33418913406b81646f3fb0b9576",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_astia_100f.json",
            bytes: 73_259,
            sha256: "4ae2bffa8a61d6b410731f58e3ff743bff05186f24ab0b1eb0d9a635939dd79e",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_provia_400f.json",
            bytes: 161_377,
            sha256: "1eb0d135bf8f53592db146b309fa111fb9e6da8e62e782687843d49db7450687",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_provia_400x.json",
            bytes: 158_429,
            sha256: "aaca666a9e3513dd60866ba0e037c9876d58011026ba15e15bdd2b3ab216bf12",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_sensia_100.json",
            bytes: 160_649,
            sha256: "9b3aff077047b8769daabd3bb538838e2c5af0a7737eff35a632d584c3c24e9b",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_sensia_200.json",
            bytes: 159_310,
            sha256: "df0fc90c965bebc4ebaf5a41582c66e8ad17813ccd81442e165171094c482b91",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_sensia_400.json",
            bytes: 159_322,
            sha256: "9b21077edd08eda55168b549ff5108e24e98d02eef5a6ce718c014e167c6d4df",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_velvia_100f.json",
            bytes: 159_898,
            sha256: "a343ee561f89c4b0e9e40e4bdb8fa1f2a4700b13695aa0f2f0e3ddbd4569b8cd",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_velvia_50.json",
            bytes: 72_047,
            sha256: "166e55e8343d8e74965d176a64b93e92d6d3895647f001e2ff017f7fc902969d",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/ilford_delta_3200.json",
            bytes: 103_367,
            sha256: "b83c32d1dffd9770cc94a8eeaa47a8cf23a9a2d4550a295416c74dd4461c4773",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/ilford_fp4_plus.json",
            bytes: 84_799,
            sha256: "942e8ed067e381af98c202f86c4b5b6813e43c170cb8acd5016e7274d0df3903",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/ilford_hp5_plus.json",
            bytes: 86_228,
            sha256: "372a13c189606f20a3ba85e1c57b086ed84c097a054f77a3192cd63a1326755c",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/ilford_mgrc_deluxe_grade2.json",
            bytes: 69_155,
            sha256: "12c5cb28e875b687bcc9a21078b8c95b8faa4b5ba7051e13f71e2a60f0f308da",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_kodachrome_200.json",
            bytes: 71_251,
            sha256: "ffd72e753b7041279ee3d9631be4fbce6c1d1732a3df08acbc626a7f508adf6b",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_kodachrome_25.json",
            bytes: 70_257,
            sha256: "c6600945458075d317bcad8b0dd234913e99988c03f1fb491791d88019c5ddbf",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_tmax_100.json",
            bytes: 66_507,
            sha256: "b8bb051bf838e64dc0a3b1e07a15c50f8127c81b03e7701dc9b648ddcbc45bec",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_trix400_d76_8min.json",
            bytes: 82_407,
            sha256: "9f75031fbd6afe8a40b4ed91d4aa7d7855a536fba8487d92713698b18c57f381",
            license: CC_BY_SA_4,
        },
    ],
};

/// The packs this build knows, newest first.
pub const PACKS: &[PackEntry] = &[SPEKTRAFILM, COUPLERS, SPEKTRAFILM_BW, NEGS];

/// The entries of profiles alone read into [`SPEKTRAFILM`]'s pack when
/// they are here ([`Store::load_with_couplers`]).
pub const EXTRA_PROFILES: &[PackEntry] = &[SPEKTRAFILM_BW, NEGS];

/// The store tests hand in for the user's ([`Store::user`]).
#[cfg(any(test, feature = "testing"))]
static TEST_STORE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The packs' places on this machine.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// The user's cache: `$XDG_CACHE_HOME/greycard/film` when that is
    /// set, else `greycard/film` under the platform's cache directory,
    /// as the lens database keeps its own. In a test build (this crate's
    /// tests, or the `testing` feature other crates' tests turn on) never
    /// the user's: the store a test handed in ([`Store::use_for_tests`]),
    /// else none, whatever `XDG_CACHE_HOME` says.
    pub fn user() -> Result<Self, Error> {
        #[cfg(any(test, feature = "testing"))]
        {
            TEST_STORE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .map(Self::at)
                .ok_or(Error::NoCacheDir)
        }
        #[cfg(not(any(test, feature = "testing")))]
        Self::users()
    }

    /// The test build's stand-in for the user's store: `root`, or none.
    #[cfg(any(test, feature = "testing"))]
    pub fn use_for_tests(root: Option<PathBuf>) {
        *TEST_STORE.lock().unwrap_or_else(|e| e.into_inner()) = root;
    }

    /// The user's own store, as a build that is not a test's has it.
    #[cfg_attr(any(test, feature = "testing"), allow(dead_code))]
    fn users() -> Result<Self, Error> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(dirs::cache_dir)
            .ok_or(Error::NoCacheDir)?;
        Ok(Self::at(base.join("greycard").join("film")))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory a pack's files keep, laid out as upstream's data
    /// directory is.
    pub fn dir(&self, entry: &PackEntry) -> PathBuf {
        self.root.join(entry.id)
    }

    /// Whether every file of the pack is here at its size. A cheap
    /// look; [`Store::load`] checks the contents.
    pub fn have(&self, entry: &PackEntry) -> bool {
        let dir = self.dir(entry);
        entry.files.iter().all(|f| {
            std::fs::metadata(dir.join(f.path)).is_ok_and(|m| m.is_file() && m.len() == f.bytes)
        })
    }

    /// The pack read, every file checked against the entry before it
    /// is parsed: the license unchanged, the same files, no more and no
    /// fewer, and each of its hash ([`Pack::open_pinned`]).
    pub fn load(&self, entry: &PackEntry) -> Result<Pack, Error> {
        let dir = self.dir(entry);
        if let Some(lic) = entry.files.iter().find(|f| f.path == pack::layout::LICENSE) {
            let bytes = pack::read_capped(&dir.join(lic.path), 1 << 20)?;
            let sha = pack::sha256_hex(&bytes);
            if sha != lic.sha256 {
                return Err(Error::Mismatch {
                    file: lic.path.into(),
                    why: format!("SHA-256 {sha}, {} wanted", lic.sha256),
                });
            }
        }
        let pin: BTreeMap<String, String> = entry
            .model_files()
            .map(|f| (f.path.to_string(), f.sha256.to_string()))
            .collect();
        let pack = Pack::open_pinned(&dir, &pin)?;
        log::info!(
            "film pack {} ({}): {} profiles",
            entry.id,
            pack.id(),
            pack.profiles.len()
        );
        Ok(pack)
    }

    /// `entry`'s profiles read into `pack`, checked against the entry
    /// first ([`Pack::add_profiles_pinned`]): an entry of profiles
    /// alone, its directory holding exactly them, each at its hash.
    /// All or nothing.
    pub fn add_profiles(&self, entry: &PackEntry, pack: &mut Pack) -> Result<(), Error> {
        let pin: BTreeMap<String, String> = entry
            .model_files()
            .map(|f| (f.path.to_string(), f.sha256.to_string()))
            .collect();
        pack.add_profiles_pinned(&self.dir(entry), &pin)?;
        log::info!(
            "film pack {}: {} profiles added",
            entry.id,
            entry.files.len()
        );
        Ok(())
    }

    fn add_extras(&self, extras: &[PackEntry], pack: &mut Pack) {
        for extra in extras {
            if !self.have(extra) {
                log::info!("film pack {}: not here", extra.id);
                continue;
            }
            if let Err(e) = self.add_profiles(extra, pack) {
                log::warn!("film pack {}: left out: {e}", extra.id);
            }
        }
    }

    /// `base` read ([`Store::load`]), with required `couplers` read
    /// into it ([`Pack::add_couplers_pinned`]), and each of `extras`
    /// that is here read into it ([`Store::add_profiles`]): missing or
    /// invalid `base` or `couplers` is an error so every machine with
    /// film renders the extras' color slides, which take the presets,
    /// identically; optional profile extras remain all-or-nothing and
    /// logged.
    pub fn load_with_couplers(
        &self,
        base: &PackEntry,
        couplers: &PackEntry,
        extras: &[PackEntry],
    ) -> Result<Pack, Error> {
        let mut pack = self.load(base)?;
        let pin: BTreeMap<String, String> = couplers
            .model_files()
            .map(|f| (f.path.to_string(), f.sha256.to_string()))
            .collect();
        pack.add_couplers_pinned(&self.dir(couplers), &pin)?;
        log::info!("film pack {}: coupler presets added", couplers.id);
        self.add_extras(extras, &mut pack);
        Ok(pack)
    }

    /// `base` read ([`Store::load`]), with each of `extras` that is
    /// here read into it ([`Store::add_profiles`]): an extra wholly
    /// here or not at all, its absence or its failure to read leaving
    /// the base as it is, said in the log. Only `base` failing is an
    /// error.
    pub fn load_with(&self, base: &PackEntry, extras: &[PackEntry]) -> Result<Pack, Error> {
        let mut pack = self.load(base)?;
        self.add_extras(extras, &mut pack);
        Ok(pack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BANDS;
    use crate::pack::layout;
    use crate::pack::tests::synthetic_profile;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-film-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        dir
    }

    fn write(root: &Path, rel: &str, bytes: &[u8]) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// A pack of two profiles, the other files small and made up, at
    /// `root`; and an entry pinning exactly its files.
    fn synthetic_pack(root: &Path) -> PackEntry {
        let film = synthetic_profile("test_film", true).to_string();
        let paper = synthetic_profile("test_paper", false).to_string();
        let mut kg3 = String::new();
        for i in 0..50 {
            kg3.push_str(&format!("{}, {}\n", 250 + 15 * i, 0.9 - 0.01 * i as f64));
        }
        let side = 4;
        let table: Vec<f32> = (0..side * side * BANDS)
            .map(|i| (i % 7) as f32 * 0.125)
            .collect();
        let files: Vec<(String, Vec<u8>)> = vec![
            (layout::LICENSE.into(), b"License: CC BY-SA 4.0\n".to_vec()),
            (
                layout::NEUTRAL_FILTERS.into(),
                br#"{"test_paper": {"TH-KG3": {"test_film": [0.0, 60.0, 50.0]}}}"#.to_vec(),
            ),
            (layout::KG3.into(), kg3.into_bytes()),
            (
                layout::SPECTRA.into(),
                crate::npy::write_f16(&[side, side, BANDS], &table),
            ),
            ("profiles/test_film.json".into(), film.into_bytes()),
            ("profiles/test_paper.json".into(), paper.into_bytes()),
        ];
        let mut pinned = Vec::new();
        for (rel, bytes) in &files {
            write(root, rel, bytes);
            pinned.push(PackFile {
                path: Box::leak(rel.clone().into_boxed_str()),
                bytes: bytes.len() as u64,
                sha256: Box::leak(pack::sha256_hex(bytes).into_boxed_str()),
                license: CC_BY_SA_4,
            });
        }
        PackEntry {
            id: "test-pack",
            name: "made up",
            source: "made up",
            upstream: None,
            mirror: None,
            files: Box::leak(pinned.into_boxed_slice()),
        }
    }

    /// Three made-up black and white profiles (a negative, a print
    /// film, and a slide) at `root`, as [`SPEKTRAFILM_BW`] lays its
    /// files out; and an entry pinning exactly them.
    fn synthetic_bw(root: &Path) -> PackEntry {
        use crate::testing::{BwKind, synthetic_bw_profile};
        let mut pinned = Vec::new();
        for (id, kind) in [
            ("test_bw", BwKind::Negative),
            ("test_bw_print", BwKind::Print),
            ("test_bw_slide", BwKind::Slide),
        ] {
            let rel = format!("profiles/{id}.json");
            let bytes = synthetic_bw_profile(id, kind, true)
                .to_string()
                .into_bytes();
            write(root, &rel, &bytes);
            pinned.push(PackFile {
                path: Box::leak(rel.into_boxed_str()),
                bytes: bytes.len() as u64,
                sha256: Box::leak(pack::sha256_hex(&bytes).into_boxed_str()),
                license: CC_BY_SA_4,
            });
        }
        PackEntry {
            id: "test-bw",
            files: Box::leak(pinned.into_boxed_slice()),
            ..SPEKTRAFILM_BW
        }
    }

    /// A made-up base pack and black and white entry in `store`.
    fn base_and_bw(store: &Store) -> (PackEntry, PackEntry) {
        let base = synthetic_pack(&store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        }));
        let bw = synthetic_bw(&store.dir(&PackEntry {
            id: "test-bw",
            ..SPEKTRAFILM_BW
        }));
        (base, bw)
    }

    fn ids<'a>(of: impl Iterator<Item = &'a Pack>) -> Vec<(Vec<String>, Vec<String>)> {
        of.map(|p| {
            (
                p.films().map(|p| p.id.clone()).collect(),
                p.prints().map(|p| p.id.clone()).collect(),
            )
        })
        .collect()
    }

    /// Without the black and white entry the pack lists the base's
    /// stocks alone; with it, the three join the films and the prints,
    /// the pack's id moves, and both entries are in it.
    #[test]
    fn the_black_and_white_profiles_join_the_pack_when_here() {
        let root = scratch("bw-join");
        let store = Store::at(&root);
        let base = synthetic_pack(&store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        }));
        let bw_dir = store.dir(&PackEntry {
            id: "test-bw",
            ..SPEKTRAFILM_BW
        });
        // The entry pinned, its files not yet here.
        let bw = synthetic_bw(&bw_dir);
        greycard_core::testing::remove_dir_retry(&bw_dir);
        let without = store.load_with(&base, &[bw]).unwrap();
        assert_eq!(
            ids([&without].into_iter()),
            [(vec!["test_film".into()], vec!["test_paper".into()])]
        );
        assert_eq!(without.id(), base.pack_id());
        assert!(base.is_in(&without) && !bw.is_in(&without));

        let bw = synthetic_bw(&bw_dir);
        assert!(store.have(&bw));
        let with = store.load_with(&base, &[bw]).unwrap();
        assert_eq!(
            ids([&with].into_iter()),
            [(
                vec!["test_bw".into(), "test_bw_slide".into(), "test_film".into()],
                vec!["test_bw_print".into(), "test_paper".into()]
            )]
        );
        assert!(with.profiles["test_bw"].is_bw());
        assert!(with.profiles["test_bw_slide"].is_slide());
        assert_ne!(with.id(), without.id(), "caches key again");
        assert!(base.is_in(&with) && bw.is_in(&with));
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The black and white entry is all three or none: one missing, one
    /// changed, one more, or a stock the base has already, and the pack
    /// is the base's as it was.
    #[test]
    fn a_half_present_or_wrong_black_and_white_entry_is_left_out() {
        let root = scratch("bw-half");
        let store = Store::at(&root);
        let (base, bw) = base_and_bw(&store);
        let dir = store.dir(&bw);
        let alone = store.load(&base).unwrap();
        let left_out = |store: &Store| {
            let mut pack = store.load(&base).unwrap();
            let refused = store.add_profiles(&bw, &mut pack);
            assert!(
                matches!(refused, Err(Error::Mismatch { .. })),
                "{refused:?}"
            );
            assert_eq!(pack.id(), alone.id(), "the pack as it was");
            assert_eq!(pack.profiles.len(), alone.profiles.len());
            let read = store.load_with(&base, &[bw]).unwrap();
            assert_eq!(read.id(), alone.id());
            assert!(!bw.is_in(&read));
        };

        // One of the three missing.
        let slide = dir.join("profiles/test_bw_slide.json");
        let kept = std::fs::read(&slide).unwrap();
        std::fs::remove_file(&slide).unwrap();
        assert!(!store.have(&bw));
        left_out(&store);
        std::fs::write(&slide, &kept).unwrap();

        // One changed, the same size: a wrong hash.
        let mut bad = kept.clone();
        let at = bad.iter().position(|b| b.is_ascii_digit()).unwrap();
        bad[at] = if bad[at] == b'1' { b'2' } else { b'1' };
        std::fs::write(&slide, &bad).unwrap();
        assert!(store.have(&bw), "have() looks at sizes only");
        left_out(&store);
        std::fs::write(&slide, &kept).unwrap();

        // One more than the entry pins.
        write(&dir, "profiles/extra.json", &kept);
        left_out(&store);
        std::fs::remove_file(dir.join("profiles/extra.json")).unwrap();

        // A stock the base has already, pinned as the entry's.
        let paper = std::fs::read(store.dir(&base).join("profiles/test_paper.json")).unwrap();
        let twice = PackEntry {
            files: Box::leak(
                vec![PackFile {
                    path: "profiles/test_paper.json",
                    bytes: paper.len() as u64,
                    sha256: Box::leak(pack::sha256_hex(&paper).into_boxed_str()),
                    license: CC_BY_SA_4,
                }]
                .into_boxed_slice(),
            ),
            id: "test-twice",
            ..bw
        };
        write(&store.dir(&twice), "profiles/test_paper.json", &paper);
        let mut pack = store.load(&base).unwrap();
        assert!(store.add_profiles(&twice, &mut pack).is_err());
        assert_eq!(pack.id(), alone.id());

        // Whole again, it reads in.
        assert!(bw.is_in(&store.load_with(&base, &[bw]).unwrap()));
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The black and white entry: darktable-spektrafilm's three
    /// profiles at the whole commit, each pinned, CC BY-SA 4.0, no file
    /// but profiles, none of the base's paths.
    #[test]
    fn the_black_and_white_entry_is_whole() {
        let e = SPEKTRAFILM_BW;
        assert_eq!(EXTRA_PROFILES, [SPEKTRAFILM_BW, NEGS]);
        assert!(PACKS.contains(&e));
        assert!(e.mirror.is_none());
        let paths: Vec<&str> = e.files.iter().map(|f| f.path).collect();
        assert_eq!(
            paths,
            [
                "profiles/kodak_2302.json",
                "profiles/kodak_doublex.json",
                "profiles/kodak_trix.json"
            ]
        );
        for f in e.files {
            assert_eq!(f.sha256.len(), 64);
            assert!(
                f.sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
            assert_eq!(f.license, CC_BY_SA_4);
            assert!(SPEKTRAFILM.files.iter().all(|b| b.path != f.path));
        }
        assert!((300_000..400_000).contains(&e.bytes()));
        assert!(e.offerable());
        assert_eq!(e.licenses(), (Some(CC_BY_SA_4), None));
        let up = e.upstream.unwrap();
        assert_eq!(up.commit.len(), 40);
        assert!(e.id.ends_with(&up.commit[..7]));
        assert_eq!(
            e.url(&e.files[1]).unwrap(),
            "https://raw.githubusercontent.com/darktable-org/darktable-spektrafilm/b15cfe18fb35ec15084f78c986b0ebc730338e6e/packs/0.3.3/profiles/kodak_doublex.json"
        );
        let note = e.license_note();
        assert_eq!(note.matches("CC BY-SA 4.0").count(), 3);
        assert!(note.contains("Andrea Volpato"));
        assert!(note.contains(&format!("darktable-spektrafilm/blob/{}/LICENSE", up.commit)));
    }

    /// The couplers entry: `presets/couplers.toml` alone at one whole
    /// commit, CC BY-SA 4.0, required by [`Store::load_with_couplers`].
    #[test]
    fn the_couplers_entry_is_whole_and_required_by_load_with_couplers() {
        let e = COUPLERS;
        assert!(PACKS.contains(&e));
        assert!(!EXTRA_PROFILES.contains(&e));
        assert!(e.mirror.is_none());
        assert_eq!(e.files.len(), 1);
        let f = e.files[0];
        assert_eq!(f.path, layout::COUPLERS_PRESETS);
        assert_eq!(f.sha256.len(), 64);
        assert!(
            f.sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_eq!(f.license, CC_BY_SA_4);
        assert!(e.offerable());
        assert_eq!(e.licenses(), (Some(CC_BY_SA_4), None));
        let up = e.upstream.unwrap();
        assert_eq!(up.commit.len(), 40);
        assert!(e.id.ends_with(&up.commit[..7]));

        let root = scratch("couplers-req");
        let store = Store::at(&root);
        let base = synthetic_pack(&store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        }));
        let couplers_dir = store.dir(&PackEntry {
            id: "test-couplers",
            ..COUPLERS
        });
        // Made-up numbers, not from presets/couplers.toml.
        let toml = br#"
[defaults.color.positive]
gamma_samelayer_rgb = [0.3, 0.2, 0.4]
[defaults.color.negative]
gamma_samelayer_rgb = [0.6, 0.5, 0.4]
[defaults.bw.positive]
gamma_samelayer_rgb = [0.2, 0.2, 0.2]
[defaults.bw.negative]
gamma_samelayer_rgb = [0.4, 0.4, 0.4]
"#;
        let couplers = PackEntry {
            id: "test-couplers",
            files: Box::leak(
                vec![PackFile {
                    path: layout::COUPLERS_PRESETS,
                    bytes: toml.len() as u64,
                    sha256: Box::leak(pack::sha256_hex(toml).into_boxed_str()),
                    license: CC_BY_SA_4,
                }]
                .into_boxed_slice(),
            ),
            ..COUPLERS
        };
        assert!(store.load_with_couplers(&base, &couplers, &[]).is_err());
        write(&couplers_dir, layout::COUPLERS_PRESETS, toml);
        let pack = store.load_with_couplers(&base, &couplers, &[]).unwrap();
        assert!(pack.couplers.is_some());
        assert!(base.is_in(&pack) && couplers.is_in(&pack));
        assert_ne!(pack.id(), base.pack_id());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The presets are for the color slides an extra entry adds. The
    /// base's stocks, a color negative and a Fuji slide with gammas of
    /// its own, and the extra's black and white ones keep the gammas and
    /// the linear couplers they had before the presets, though the file
    /// has numbers for each.
    #[test]
    fn only_an_extra_entrys_color_slides_take_the_coupler_presets() {
        use crate::curves::Couplers;
        use crate::pack::{CouplersPresets, Polarity};
        use crate::testing::{BwKind, synthetic_bw_profile};

        let root = scratch("couplers-who");
        let store = Store::at(&root);
        let pinned = |dir: &Path, rel: &str, bytes: &[u8]| {
            write(dir, rel, bytes);
            PackFile {
                path: Box::leak(rel.to_string().into_boxed_str()),
                bytes: bytes.len() as u64,
                sha256: Box::leak(pack::sha256_hex(bytes).into_boxed_str()),
                license: CC_BY_SA_4,
            }
        };
        let slide = |id: &str| {
            let mut v = synthetic_profile(id, true);
            v["info"]["type"] = serde_json::json!("positive");
            v["info"]["target_print"] = serde_json::json!(null);
            v.to_string().into_bytes()
        };

        let base_dir = store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        });
        let base = synthetic_pack(&base_dir);
        let mut files = base.files.to_vec();
        files.push(pinned(
            &base_dir,
            "profiles/fujifilm_velvia_100.json",
            &slide("fujifilm_velvia_100"),
        ));
        let base = PackEntry {
            files: Box::leak(files.into_boxed_slice()),
            ..base
        };

        let extra = PackEntry {
            id: "test-extra",
            ..NEGS
        };
        let dir = store.dir(&extra);
        let bw = |id, kind| {
            synthetic_bw_profile(id, kind, true)
                .to_string()
                .into_bytes()
        };
        let extra = PackEntry {
            files: Box::leak(
                vec![
                    pinned(
                        &dir,
                        "profiles/test_bw.json",
                        &bw("test_bw", BwKind::Negative),
                    ),
                    pinned(
                        &dir,
                        "profiles/test_bw_slide.json",
                        &bw("test_bw_slide", BwKind::Slide),
                    ),
                    pinned(&dir, "profiles/test_slide.json", &slide("test_slide")),
                ]
                .into_boxed_slice(),
            ),
            ..extra
        };

        // Made-up numbers, not from presets/couplers.toml.
        let toml = br#"
[defaults.color.positive]
gamma_samelayer_rgb = [0.3, 0.2, 0.4]
[defaults.color.negative]
gamma_samelayer_rgb = [0.6, 0.5, 0.4]
[defaults.bw.positive]
gamma_samelayer_rgb = [0.2, 0.2, 0.2]
[defaults.bw.negative]
gamma_samelayer_rgb = [0.4, 0.4, 0.4]
[fujifilm_velvia_100]
gamma_samelayer_rgb = [0.7, 0.8, 0.9]
[test_slide]
gamma_interlayer_r_to_gb = [0.25, 0.15]
"#;
        let couplers = PackEntry {
            id: "test-couplers",
            ..COUPLERS
        };
        let file = pinned(&store.dir(&couplers), layout::COUPLERS_PRESETS, toml);
        let couplers = PackEntry {
            files: Box::leak(vec![file].into_boxed_slice()),
            ..couplers
        };

        let pack = store
            .load_with_couplers(&base, &couplers, &[extra])
            .unwrap();
        assert!(extra.is_in(&pack) && couplers.is_in(&pack));
        let of = |id: &str| pack.couplers_for(&pack.profiles[id]);

        let negative = of("test_film");
        assert_eq!(
            negative,
            Couplers::for_film("test_film", Polarity::Negative)
        );
        assert!(!negative.langmuir);
        let fuji = of("fujifilm_velvia_100");
        assert_eq!(
            fuji,
            Couplers::for_film("fujifilm_velvia_100", Polarity::Positive)
        );
        assert!(!fuji.langmuir);
        for id in ["test_bw", "test_bw_slide"] {
            let c = of(id);
            assert_eq!(c, Couplers::for_profile(&pack.profiles[id]), "{id}");
            assert!(!c.langmuir, "{id}");
        }

        let added = of("test_slide");
        assert!(added.langmuir);
        assert_eq!(added.samelayer, [0.3, 0.2, 0.4]);
        assert_eq!(added.r_to_gb, [0.25, 0.15]);
        assert_eq!(
            added,
            CouplersPresets::from_toml(toml)
                .unwrap()
                .for_profile(&pack.profiles["test_slide"])
        );
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The Negs entry: 7 additional B&W profiles and 14 datasheet-backed
    /// slide profiles at one whole commit, each pinned, CC BY-SA 4.0,
    /// profiles only, none overlapping `SPEKTRAFILM` or `SPEKTRAFILM_BW`.
    #[test]
    fn the_negs_entry_is_whole() {
        let e = NEGS;
        assert!(PACKS.contains(&e));
        assert!(EXTRA_PROFILES.contains(&e));
        assert!(e.mirror.is_none());
        assert_eq!(e.files.len(), 21);
        let mut paths: Vec<&str> = e.files.iter().map(|f| f.path).collect();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), e.files.len());
        for f in e.files {
            assert!(
                f.path.starts_with("profiles/") && f.path.ends_with(".json"),
                "{}",
                f.path
            );
            assert_eq!(f.sha256.len(), 64);
            assert!(
                f.sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
            assert_eq!(f.license, CC_BY_SA_4);
            assert!(SPEKTRAFILM.files.iter().all(|b| b.path != f.path));
            assert!(SPEKTRAFILM_BW.files.iter().all(|b| b.path != f.path));
        }
        assert!((2_000_000..2_500_000).contains(&e.bytes()));
        assert!(e.offerable());
        assert_eq!(e.licenses(), (Some(CC_BY_SA_4), None));
        let up = e.upstream.unwrap();
        assert_eq!(up.commit.len(), 40);
        assert!(e.id.ends_with(&up.commit[..7]));
        assert_eq!(
            e.url(&e.files[0]).unwrap(),
            format!(
                "https://raw.githubusercontent.com/noahhaasis/negs/{}/data/{}",
                up.commit, e.files[0].path
            )
        );
        let note = e.license_note();
        assert_eq!(note.matches("CC BY-SA 4.0").count(), e.files.len() + 1);
        assert!(note.contains("fotufilm.com"));
        assert!(note.contains("noahhaasis/negs"));
    }

    #[test]
    fn a_pack_reads_whole_and_checks_against_its_entry() {
        let root = scratch("whole");
        let store = Store::at(&root);
        let entry = synthetic_pack(&store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        }));
        assert!(store.have(&entry));
        let pack = store.load(&entry).unwrap();
        assert_eq!(
            pack.films().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["test_film"]
        );
        assert_eq!(
            pack.prints().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["test_paper"]
        );
        assert_eq!(pack.spectra.side, 4);
        assert_eq!(
            pack.spectra.at(1, 2)[3],
            (((4 + 2) * BANDS + 3) % 7) as f32 * 0.125
        );
        assert_eq!(
            pack.neutral_filters
                .get("test_paper", "TH-KG3", "test_film"),
            Some([0.0, 60.0, 50.0])
        );
        let lamp = pack.illuminant(crate::Illuminant::TungstenKg3).unwrap();
        assert!((lamp.iter().sum::<f64>() / BANDS as f64 - 1.0).abs() < 1e-12);
        // The id is the entry's, and moves with any file's contents.
        assert_eq!(pack.id(), entry.pack_id());
        assert_eq!(pack.id().len(), 16);
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_changed_extra_or_missing_file_is_refused() {
        let root = scratch("refused");
        let store = Store::at(&root);
        let dir = store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        });
        let entry = synthetic_pack(&dir);
        let before = store.load(&entry).unwrap().id();

        // One value changed: the same size, another hash.
        let rel = layout::NEUTRAL_FILTERS;
        let good = std::fs::read(dir.join(rel)).unwrap();
        let changed = String::from_utf8(good.clone())
            .unwrap()
            .replace("60.0", "61.0");
        write(&dir, rel, changed.as_bytes());
        assert!(store.have(&entry), "have() looks at sizes only");
        assert!(matches!(store.load(&entry), Err(Error::Mismatch { .. })));
        assert_ne!(Pack::open(&dir).unwrap().id(), before);
        write(&dir, rel, &good);

        // A license changed.
        let lic = std::fs::read(dir.join(layout::LICENSE)).unwrap();
        write(&dir, layout::LICENSE, b"License: something else\n");
        assert!(matches!(store.load(&entry), Err(Error::Mismatch { .. })));
        write(&dir, layout::LICENSE, &lic);

        // A profile more than the entry pins.
        let extra = synthetic_profile("extra", true).to_string();
        write(&dir, "profiles/extra.json", extra.as_bytes());
        assert!(matches!(store.load(&entry), Err(Error::Mismatch { .. })));
        std::fs::remove_file(dir.join("profiles/extra.json")).unwrap();

        // A profile fewer.
        let paper = dir.join("profiles/test_paper.json");
        let kept = std::fs::read(&paper).unwrap();
        std::fs::remove_file(&paper).unwrap();
        assert!(!store.have(&entry));
        assert!(matches!(store.load(&entry), Err(Error::Mismatch { .. })));
        std::fs::write(&paper, kept).unwrap();

        assert_eq!(store.load(&entry).unwrap().id(), before);
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_changed_byte_is_a_mismatch_before_any_parse() {
        let root = scratch("byte");
        let store = Store::at(&root);
        let dir = store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        });
        let entry = synthetic_pack(&dir);
        let rel = "profiles/test_film.json";
        let good = std::fs::read(dir.join(rel)).unwrap();
        // The opening brace made a bracket: unparseable, and a parse
        // would say so; the pin must say it first.
        let mut bad = good.clone();
        bad[0] = b'[';
        write(&dir, rel, &bad);
        assert!(matches!(Pack::open(&dir), Err(Error::Json { .. })));
        match store.load(&entry) {
            Err(Error::Mismatch { file, .. }) => assert_eq!(file, rel),
            other => panic!("{other:?}"),
        }
        // A digit changed: still parseable, still refused.
        let text = String::from_utf8(good.clone()).unwrap();
        let at = text.find("0.2").unwrap() + 2;
        let mut bad = good.clone();
        bad[at] = b'3';
        write(&dir, rel, &bad);
        assert!(Pack::open(&dir).is_ok());
        match store.load(&entry) {
            Err(Error::Mismatch { file, .. }) => assert_eq!(file, rel),
            other => panic!("{other:?}"),
        }
        write(&dir, rel, &good);
        store.load(&entry).unwrap();
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn malformed_files_are_errors_not_panics() {
        let root = scratch("malformed");
        synthetic_pack(&root);
        let cases: &[(&str, &[u8])] = &[
            (layout::SPECTRA, b"\x93NUMPY\x01\x00\xff\xff"),
            (layout::SPECTRA, b""),
            (layout::KG3, b"380, 1\n"),
            (layout::NEUTRAL_FILTERS, b"{\"a\": "),
            ("profiles/test_film.json", b"[]"),
            ("profiles/test_film.json", &[0xff; 64]),
        ];
        for (rel, bytes) in cases {
            let good = std::fs::read(root.join(rel)).unwrap();
            write(&root, rel, bytes);
            assert!(Pack::open(&root).is_err(), "{rel} as {bytes:?}");
            write(&root, rel, &good);
        }
        // Every truncation of a profile and of the table.
        for rel in ["profiles/test_paper.json", layout::SPECTRA] {
            let good = std::fs::read(root.join(rel)).unwrap();
            for cut in (0..good.len()).step_by(997) {
                write(&root, rel, &good[..cut]);
                assert!(Pack::open(&root).is_err(), "{rel} cut at {cut}");
            }
            write(&root, rel, &good);
        }
        Pack::open(&root).unwrap();
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn an_oversized_file_is_refused_before_it_is_read() {
        let root = scratch("oversized");
        synthetic_pack(&root);
        let big = vec![b' '; pack::limits::PROFILE_BYTES as usize + 1];
        write(&root, "profiles/test_film.json", &big);
        assert!(matches!(Pack::open(&root), Err(Error::TooLarge { .. })));
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn the_registry_entry_is_whole() {
        let e = SPEKTRAFILM;
        assert!(e.mirror.is_none(), "fetched from upstream, not a mirror");
        let profiles = e
            .files
            .iter()
            .filter(|f| f.path.starts_with("profiles/"))
            .count();
        assert_eq!(profiles, 28);
        for required in [
            layout::LICENSE,
            layout::NEUTRAL_FILTERS,
            layout::KG3,
            layout::SPECTRA,
        ] {
            assert!(e.files.iter().any(|f| f.path == required), "{required}");
        }
        let mut paths: Vec<&str> = e.files.iter().map(|f| f.path).collect();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), e.files.len());
        for f in e.files {
            assert_eq!(f.sha256.len(), 64);
            assert!(
                f.sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
            assert!(!f.path.contains("..") && !f.path.starts_with('/'));
        }
        assert!((11_000_000..13_000_000).contains(&e.bytes()));
        // The profiles and the license file are CC BY-SA 4.0, as the
        // license file says; the rest state none of their own and are
        // under the repository's GPL-3.0-or-later.
        for f in e.files {
            let want = if f.path.starts_with("profiles/") || f.path == layout::LICENSE {
                CC_BY_SA_4
            } else {
                SPEKTRAFILM_REPOSITORY
            };
            assert_eq!(f.license, want, "{}", f.path);
        }
        assert!(matches!(
            SPEKTRAFILM_REPOSITORY,
            FileLicense::Repository(l) if l.name == "GPL-3.0-or-later"
        ));
        assert_eq!(e.unstated().count(), 0);
        assert!(e.offerable());
        assert_eq!(
            e.licenses(),
            (Some(CC_BY_SA_4), Some(SPEKTRAFILM_REPOSITORY))
        );
        // Each file from upstream's raw file at the whole commit.
        let up = e.upstream.unwrap();
        assert_eq!(up.commit.len(), 40);
        assert!(up.commit.starts_with("3bb2c2d"));
        assert!(e.id.ends_with(&up.commit[..7]));
        assert_eq!(
            e.url(&e.files[3]).unwrap(),
            "https://raw.githubusercontent.com/andreavolpato/spektrafilm/3bb2c2d2801ff68b92019cf1dbcbb133d60832bc/src/spektrafilm/data/luts/spectral_upsampling/irradiance_xy_tc.npy"
        );
        let note = e.license_note();
        assert!(note.contains("the repository's, GPL-3.0-or-later"));
        assert_eq!(note.matches("the repository's").count(), 3);
        assert_eq!(note.matches("CC BY-SA 4.0").count(), 29);
    }

    /// A file whose license is unstated keeps the pack from being
    /// offered, as does a pack with nowhere to fetch it from.
    #[test]
    fn an_unstated_license_or_no_source_blocks_the_offer() {
        let files: &'static [PackFile] = Box::leak(
            SPEKTRAFILM
                .files
                .iter()
                .map(|f| PackFile {
                    license: if f.path == layout::KG3 {
                        UNSTATED
                    } else {
                        f.license
                    },
                    ..*f
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        let held = PackEntry {
            files,
            ..SPEKTRAFILM
        };
        assert_eq!(
            held.unstated().map(|f| f.path).collect::<Vec<_>>(),
            [layout::KG3]
        );
        assert!(!held.offerable());
        assert_eq!(held.licenses(), (Some(CC_BY_SA_4), None));
        assert!(held.license_note().contains("unstated"));
        let nowhere = PackEntry {
            upstream: None,
            ..SPEKTRAFILM
        };
        assert!(!nowhere.offerable());
        assert_eq!(nowhere.url(&SPEKTRAFILM.files[0]), None);
        // A mirror stands in for upstream when there is one.
        let mirrored = PackEntry {
            mirror: Some("https://example.org/pack/"),
            ..SPEKTRAFILM
        };
        assert_eq!(
            mirrored.url(&SPEKTRAFILM.files[0]).unwrap(),
            "https://example.org/pack/license/SPEKTRAFILM_LICENSE.txt"
        );
    }
}
