//! The models this build knows: where each comes from, what it weighs,
//! its hash, and its license. Nothing here is bundled; the store
//! fetches a model the first time it is wanted, after the license has
//! been shown.

/// One file of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct File {
    /// The name it keeps in the store. ONNX external data must keep
    /// the name the graph refers to.
    pub name: &'static str,
    /// On Hugging Face, `resolve/<commit>/`, never a branch, so what a
    /// release fetches cannot move under it. A new upload is a new
    /// commit here and a new size and hash below.
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct License {
    pub name: &'static str,
    pub url: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    /// Stable, also the store directory: changes when the files do.
    pub id: &'static str,
    pub name: &'static str,
    /// What it is for, in a few words, for a listing to print.
    pub purpose: &'static str,
    /// The kind of work it does, which a listing groups it by.
    pub kind: Kind,
    /// Who made it and where the weights were published.
    pub source: &'static str,
    pub license: License,
    /// For a file greycard publishes itself, changed from the
    /// upstream one: what changed, and the upstream license's notice,
    /// both written into the note beside the files.
    pub modified: Option<Modified>,
    /// The id of the model whose directory this one's files go in,
    /// when its graphs name that one's data by file name; None for a
    /// directory of its own ([`Model::dir`]).
    pub beside: Option<&'static str>,
    pub files: &'static [File],
}

/// The kind of work a model does, in the order a listing shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A mask: what in the picture is a subject, the sky, a person.
    Mask,
    /// What was behind what the remove takes out.
    Remove,
    /// Learned denoise and demosaic.
    Denoise,
}

/// A model file greycard changed and publishes under the upstream
/// license.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modified {
    /// What greycard changed, in a sentence.
    pub what: &'static str,
    /// The upstream license's text as its copyright holders give it:
    /// the copyright line and the permission notice, which a license
    /// such as MIT requires to go with every copy.
    pub notice: &'static str,
}

impl Model {
    /// The store directory its files go in: its own id, or the id of
    /// the model it sits [`beside`](Model::beside).
    pub fn dir(&self) -> &'static str {
        self.beside.unwrap_or(self.id)
    }

    /// The license note's file name in that directory: `LICENSE.txt`,
    /// or named by the id for a model beside another, so the two notes
    /// do not overwrite each other.
    pub fn license_file(&self) -> String {
        match self.beside {
            None => "LICENSE.txt".into(),
            Some(_) => format!("LICENSE-{}.txt", self.id),
        }
    }

    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// The note written beside the files.
    pub fn license_note(&self) -> String {
        let line = |f: &File| {
            format!(
                "  {} ({} bytes, sha256 {})\n    from {}",
                f.name, f.bytes, f.sha256, f.url
            )
        };
        let mut files: Vec<String> = self.files.iter().map(line).collect();
        if let Some(f) = core_ml_file(self) {
            files.push(format!("{}\n    on a Mac, for Core ML", line(f)));
        }
        let provenance = match self.modified {
            Some(m) => format!(
                "Downloaded by greycard on first use. greycard publishes these files, modified from the original under its license: {what}\n\nThe original's license:\n\n{notice}",
                what = m.what,
                notice = m.notice,
            ),
            None => {
                "Downloaded by greycard on first use. greycard does not redistribute these files."
                    .to_string()
            }
        };
        format!(
            "{name}\n\nLicense: {lic} <{licurl}>\nSource: {source}\n\nFiles:\n{files}\n\n{provenance}\n",
            name = self.name,
            lic = self.license.name,
            licurl = self.license.url,
            source = self.source,
            files = files.join("\n"),
        )
    }
}

/// BiRefNet lite: salient-object matting, for Subject and Background.
pub const SUBJECT: Model = Model {
    id: "birefnet-lite-2024-fp16",
    name: "BiRefNet lite (Zheng et al.), fp16, ONNX export by onnx-community",
    purpose: "the Subject and Background masks",
    kind: Kind::Mask,
    source: "https://github.com/ZhengPeng7/BiRefNet and https://huggingface.co/onnx-community/BiRefNet_lite-ONNX",
    license: License {
        name: "MIT",
        url: "https://github.com/ZhengPeng7/BiRefNet/blob/main/LICENSE",
    },
    modified: None,
    beside: None,
    files: &[File {
        name: "model_fp16.onnx",
        url: "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba131738a16dff04aab8bdf8dc32e3ac1/onnx/model_fp16.onnx",
        bytes: 114_538_221,
        sha256: "d39b897ceb16ae654c1731f3dba0cf9b368d9cae74b5a57459b455cc8bfec402",
    }],
};

/// BiRefNet's license, as its repository gives it
/// (https://github.com/ZhengPeng7/BiRefNet/blob/main/LICENSE), for the
/// note beside the copy greycard publishes.
const BIREFNET_LICENSE: &str = "MIT License

Copyright (c) 2024 ZhengPeng

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
";

/// BiRefNet lite rewritten so ONNX Runtime's WebGPU provider runs all
/// of it (notes, "BiRefNet on WebGPU"): the same weights and, on the
/// CPU, the same answer to the bit. Made from `SUBJECT`'s file by
/// `tools/ai/birefnet_webgpu.py rewrite`, which gives these exact
/// bytes with the versions in `tools/ai/requirements.txt`. What the
/// Subject mask prefers where WebGPU is on offer; see
/// `subject::model_for`.
pub const SUBJECT_WEBGPU: Model = Model {
    id: "birefnet-lite-2024-fp16-webgpu",
    name: "BiRefNet lite (Zheng et al.), fp16, ONNX export by onnx-community, rewritten by greycard for WebGPU",
    purpose: "the Subject and Background masks, on the GPU",
    kind: Kind::Mask,
    source: "https://github.com/ZhengPeng7/BiRefNet and https://huggingface.co/onnx-community/BiRefNet_lite-ONNX, rewritten by https://github.com/jessolmstead/greycard (tools/ai/birefnet_webgpu.py)",
    license: License {
        name: "MIT",
        url: "https://github.com/ZhengPeng7/BiRefNet/blob/main/LICENSE",
    },
    modified: Some(Modified {
        what: "the decoder's Splits of more than fifteen outputs are Slices, the Sums are Adds, and the deformable convolutions' int64 coordinate arithmetic is fp16; the weights are untouched.",
        notice: BIREFNET_LICENSE,
    }),
    beside: None,
    files: &[File {
        name: "model_fp16_webgpu.onnx",
        url: "https://huggingface.co/jessolmstead/BiRefNet_lite-ONNX-webgpu/resolve/0333e93b8f3f76f89ae7c6942b0d53ac1ed21318/model_fp16_webgpu.onnx",
        bytes: 113_778_088,
        sha256: "0a019d6ba73c9cedc9a251f8c9390b196ff6399acd281a2872692861abbd78c2",
    }],
};

/// SAM 2.1 Hiera small: segment anything from points and boxes, for
/// Objects. The encoder runs once an image, the decoder once a prompt.
pub const SAM: Model = Model {
    id: "sam2.1-hiera-small-fp32",
    name: "Segment Anything 2.1, Hiera small (Meta), ONNX export by onnx-community",
    purpose: "the Object mask, from points and boxes",
    kind: Kind::Mask,
    source: "https://github.com/facebookresearch/sam2 and https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX",
    license: License {
        name: "Apache-2.0",
        url: "https://github.com/facebookresearch/sam2/blob/main/LICENSE",
    },
    modified: None,
    beside: None,
    files: &[
        File {
            name: "vision_encoder.onnx",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/a7df49d8de14b9d2e4504d1687b0d568f905fd8d/onnx/vision_encoder.onnx",
            bytes: 467_440,
            sha256: "aacf1f7137bb6fffcf6bf166abcfabe28f57a76059254f3fb611c4a64a208119",
        },
        File {
            name: "vision_encoder.onnx_data",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/a7df49d8de14b9d2e4504d1687b0d568f905fd8d/onnx/vision_encoder.onnx_data",
            bytes: 162_476_288,
            sha256: "260fd1f0a34e72a3dc79a739e563b4facc0ba75504818b433a1f808e66637456",
        },
        File {
            name: "prompt_encoder_mask_decoder.onnx",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/a7df49d8de14b9d2e4504d1687b0d568f905fd8d/onnx/prompt_encoder_mask_decoder.onnx",
            bytes: 213_114,
            sha256: "079c59b261f723ff5c6a125e69b0170a957b21c58738c28d2b0394ecd0587d7f",
        },
        File {
            name: "prompt_encoder_mask_decoder.onnx_data",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/a7df49d8de14b9d2e4504d1687b0d568f905fd8d/onnx/prompt_encoder_mask_decoder.onnx_data",
            bytes: 20_958_208,
            sha256: "f9e59a584ab8ced21fa812c211bc01084204db1c9e92a5ef4fb3a49972b4e864",
        },
    ],
};

/// SAM 2.1 Hiera large: [`SAM`]'s bigger sibling with the same inputs
/// and answers, for an Object asked of it. Its edges are crisper on
/// most pictures and its encoder about three times as long; the encoder
/// is the fp16 export, half the download. A Sky's outline is always
/// [`SAM`]'s.
pub const SAM_LARGE: Model = Model {
    id: "sam2.1-hiera-large-fp16",
    name: "Segment Anything 2.1 Large (Meta), Hiera large, fp16 image encoder, ONNX export by onnx-community",
    purpose: "the Object mask with its Model at Large: finer edges, slower to make",
    kind: Kind::Mask,
    source: "https://github.com/facebookresearch/sam2 and https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX",
    license: License {
        name: "Apache-2.0",
        url: "https://github.com/facebookresearch/sam2/blob/main/LICENSE",
    },
    modified: None,
    beside: None,
    files: &[
        File {
            name: "vision_encoder_fp16.onnx",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX/resolve/f77aa0cb60f91ab60413af243026a393424ab069/onnx/vision_encoder_fp16.onnx",
            bytes: 1_106_759,
            sha256: "fd03090acb1ffff8e2dd8925602a67cb6523904417fceddb9811c67b487d2c37",
        },
        File {
            name: "vision_encoder_fp16.onnx_data",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX/resolve/f77aa0cb60f91ab60413af243026a393424ab069/onnx/vision_encoder_fp16.onnx_data",
            bytes: 444_268_128,
            sha256: "582e72fd400e4012cedeb9109b0e7cbe61100bd7b1fe2dcf35a42ff6381fd472",
        },
        File {
            name: "prompt_encoder_mask_decoder.onnx",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX/resolve/f77aa0cb60f91ab60413af243026a393424ab069/onnx/prompt_encoder_mask_decoder.onnx",
            bytes: 213_114,
            sha256: "a21b3b09f6e5f5838d630d92a150914ca58f8f58b603b8f53fc32b03da982203",
        },
        File {
            name: "prompt_encoder_mask_decoder.onnx_data",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX/resolve/f77aa0cb60f91ab60413af243026a393424ab069/onnx/prompt_encoder_mask_decoder.onnx_data",
            bytes: 20_958_208,
            sha256: "bfdcd4f7ee04298a82fe1aaf1bd7b8edf544d36901e1a886f01892fb915bd63c",
        },
    ],
};

/// The SAM License, which goes with every copy of SAM 3 and of what is
/// made from it: Meta's copyright line, as its source files carry it,
/// and the agreement as `facebookresearch/sam3` gives it.
const SAM_LICENSE: &str = concat!(
    "Copyright (c) Meta Platforms, Inc. and affiliates. All Rights Reserved\n\n",
    include_str!("sam_license.txt"),
);

/// SAM 3 (Meta): segment by a phrase, for the People mask. Our export
/// of Meta's `sam3.pt` (`tools/ai/sam3_trial/export.py` and
/// `fp16.py`): the image encoder in fp16, once a picture or a crop;
/// the decoder once a phrase; and the phrases' decoder inputs as a
/// table (`table.py`), so no text encoder ships. See `sam3`.
pub const SAM3: Model = Model {
    id: "sam3-fp16-top16-1",
    name: "SAM 3 (Meta), fp16 image encoder, ONNX export by greycard",
    purpose: "the People mask: a person, or a part of one, asked for by name",
    kind: Kind::Mask,
    source: "https://github.com/facebookresearch/sam3 and https://huggingface.co/facebook/sam3, exported by https://github.com/jessolmstead/greycard (tools/ai/sam3_trial/export.py, fp16.py, table.py)",
    license: License {
        name: "SAM License",
        url: "https://github.com/facebookresearch/sam3/blob/main/LICENSE",
    },
    modified: Some(Modified {
        what: "converted to ONNX (with Kentaro Wada's traceable rotary encoding, wkentaro/sam3 at 812de8a), the image encoder converted to fp16, the decoder made to return the sixteen best queries with the presence score apart, and a fixed set of phrases run through the language encoder once and stored as a table; the weights are otherwise untouched.",
        notice: SAM_LICENSE,
    }),
    beside: None,
    files: &[
        File {
            name: "sam3_image_encoder_fp16.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-sam3/resolve/1e8b05a723c0dfa07b932c6748c75dd77b7cbaa3/sam3_image_encoder_fp16.onnx",
            bytes: 908_762_234,
            sha256: "dd4733a6882264d0ab00599acd6ece3dd700f9b61b7976369b956ce41d88c23d",
        },
        File {
            name: "sam3_decoder.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-sam3/resolve/1e8b05a723c0dfa07b932c6748c75dd77b7cbaa3/sam3_decoder.onnx",
            bytes: 129_854_990,
            sha256: "7c205232b0698d532731fd5fa206cdea694717de69c0d8e88997a14027425564",
        },
        File {
            name: "sam3_presets.bin",
            url: "https://huggingface.co/jessolmstead/greycard-sam3/resolve/1e8b05a723c0dfa07b932c6748c75dd77b7cbaa3/sam3_presets.bin",
            bytes: 524_962,
            sha256: "a1c205ef7e4374a6a9072928339d957eb78f78efa01b5cf170fe0f6ff92d6917",
        },
    ],
};

/// EoMT's license, as its repository gives it
/// (https://github.com/tue-mps/eomt/blob/master/LICENSE), for the note
/// beside the export greycard publishes.
const EOMT_LICENSE: &str = "MIT License

Copyright (c) 2025 Mobile Perception Systems Lab at TU/e

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
";

/// EoMT-S (Kerssies et al.), COCO panoptic at 640: every pixel's class
/// among COCO's 133, of which the Sky shape reads the sky
/// (`sky::SKY_CLASS`). greycard's ONNX export of the published weights,
/// made by `tools/ai/eomt_export.py`, which gives these exact bytes
/// with the versions in `tools/ai/requirements.txt`. Its DINOv2
/// backbone is Meta's, under Apache-2.0.
pub const SKY: Model = Model {
    id: "eomt-s-coco-panoptic-640",
    name: "EoMT-S (Kerssies et al.), COCO panoptic 640, ONNX export by greycard",
    purpose: "the Sky mask: where the picture's sky is",
    kind: Kind::Mask,
    source: "https://github.com/tue-mps/eomt and https://huggingface.co/tue-mps/coco_panoptic_eomt_small_640_2x (backbone: DINOv2, https://github.com/facebookresearch/dinov2, Apache-2.0), exported by https://github.com/jessolmstead/greycard (tools/ai/eomt_export.py)",
    license: License {
        name: "MIT",
        url: "https://github.com/tue-mps/eomt/blob/master/LICENSE",
    },
    modified: Some(Modified {
        what: "an ONNX export of the published weights (revision 10f5326) at a fixed 640 by 640 input, traced from the transformers port; the weights are untouched.",
        notice: EOMT_LICENSE,
    }),
    beside: None,
    files: &[File {
        name: "eomt-s-coco-640.onnx",
        url: "https://huggingface.co/jessolmstead/greycard-sky/resolve/c30732066a8e738b971a458906af01ca02174728/eomt-s-coco-640.onnx",
        bytes: 96_025_182,
        sha256: "805ed0fb363784811a7f3979335c2c64a7d40f91ae943326f79a56ff477f372d",
    }],
};

/// Depth Anything 3's license, as the `depth-anything-3` package
/// (0.1.1, from https://github.com/ByteDance-Seed/Depth-Anything-3)
/// carries it, which Apache-2.0 wants with every copy of what is made
/// from it, after the copyright line the model code's files carry.
const DA3_LICENSE: &str = concat!(
    "Copyright (c) 2025 ByteDance Ltd. and/or its affiliates\n\n",
    include_str!("da3_license.txt"),
);

/// The commit a file not yet published names: forty zeros, which the
/// store refuses to fetch ([`published`]), so an entry can carry its
/// real name, size, and hash before its host is chosen.
pub const UNPUBLISHED: &str = "0000000000000000000000000000000000000000";

/// Whether `file` is on its host: its URL names a commit other than
/// [`UNPUBLISHED`].
pub fn published(file: &File) -> bool {
    !file.url.contains(&format!("/resolve/{UNPUBLISHED}/"))
}

/// Depth Anything 3 Metric Large (ByteDance Seed): how far each pixel
/// is, for the Depth mask. greycard's ONNX export of the published
/// weights with a free height and width, made by
/// `tools/ai/da3_export.py`, which gives these exact bytes with the
/// versions it names. Its fp16 copy is the file Core ML opens
/// ([`core_ml_file`]). See `depth`.
pub const DEPTH: Model = Model {
    id: "da3-metric-large-1",
    name: "Depth Anything 3 Metric Large (ByteDance Seed), ONNX export by greycard",
    purpose: "the Depth mask: how far each part of the picture is",
    kind: Kind::Mask,
    source: "https://github.com/ByteDance-Seed/Depth-Anything-3 and https://huggingface.co/depth-anything/DA3METRIC-LARGE (revision 4010e39), exported by https://github.com/jessolmstead/greycard (tools/ai/da3_export.py)",
    license: License {
        name: "Apache-2.0",
        url: "https://github.com/ByteDance-Seed/Depth-Anything-3/blob/main/LICENSE",
    },
    modified: Some(Modified {
        what: "an ONNX export (opset 17, fp32) of the published weights with a free height and width: DINOv2's positional-embedding interpolation and the head's last upsample take their sizes from the image in the graph, as the model code does in Python; and an fp16 copy for Core ML. The weights are otherwise untouched.",
        notice: DA3_LICENSE,
    }),
    beside: None,
    files: &[File {
        name: "da3-metric-large.onnx",
        url: "https://huggingface.co/jessolmstead/greycard-depth/resolve/fedb379df51d0304b50b4c7b77a5fa878346ebbb/da3-metric-large.onnx",
        bytes: 1_337_142_875,
        sha256: "485e34396e86e6ae8d3e655695234bb83c0e393694638a1ae2295add44ca4ba7",
    }],
};

/// LaMa's license, as its repository gives it
/// (https://github.com/advimman/lama/blob/main/LICENSE), which
/// Apache-2.0 wants with every copy of what is made from it.
const LAMA_LICENSE: &str = include_str!("lama_license.txt");

/// LaMa (big-lama): fills a hole from what is around it, for the
/// eraser. greycard's export of the published checkpoint at any height
/// and width that are multiples of 8, its Fourier transforms written
/// as matrix products so it runs whole on WebGPU. It replaced Carve's
/// fixed 512 export (`big-lama-carve-fp32`), which is [`RETIRED`].
pub const FILL: Model = Model {
    id: "big-lama-dynamic-fp32",
    name: "LaMa (Suvorov et al.), big-lama, ONNX export by greycard",
    purpose: "the eraser: what was behind what it removes",
    kind: Kind::Remove,
    source: "https://github.com/advimman/lama (big-lama), exported by https://github.com/jessolmstead/greycard (tools/ai/lama_export.py) and published at https://huggingface.co/jessolmstead/greycard-lama",
    license: License {
        name: "Apache-2.0",
        url: "https://github.com/advimman/lama/blob/main/LICENSE",
    },
    modified: Some(Modified {
        what: "an ONNX export (opset 21, fp32) of the generator in big-lama's checkpoint with a dynamic height and width, its rfftn and irfftn written as the same transforms by matrix products, and LaMa's own masking and compositing around it; the weights are untouched.",
        notice: LAMA_LICENSE,
    }),
    beside: None,
    files: &[File {
        name: "big-lama-dynamic-fp32.onnx",
        url: "https://huggingface.co/jessolmstead/greycard-lama/resolve/935b224346521b6202d45d482b82a04b30d9c92d/big-lama-dynamic-fp32.onnx",
        bytes: 209_024_270,
        sha256: "5f39f5e80b91596fd50f3227858c97912dabc0ffbd4796f21ca688529abb8771",
    }],
};

/// The notice that goes with every copy of RORem's weights: why the
/// base's CreativeML Open RAIL++-M License carries through, the two
/// training sets the paper names, and the license as Stability AI
/// gives it.
const ROREM_LICENSE: &str = include_str!("rorem_license.txt");

/// RORem-mixed (Li et al.): SDXL inpainting fine-tuned on removal
/// pairs, for the generative remove. greycard's ONNX export, all fp16:
/// the UNet at a latent of 64 and of 128 (512 and 1024 pixels), two
/// graphs over one data file, and the VAE's encoder and decoder at
/// each size. The text encoders do not ship: the model takes the
/// empty prompt, whose embeddings are here as raw little-endian fp16,
/// `prompt_embeds.f16` [1, 77, 2048], `text_embeds.f16` [1, 1280], and
/// `time_ids.f16` [1, 6] (the size conditioning at 1024: original
/// height and width, crop top and left, target height and width). See
/// `remove`.
pub const REMOVE: Model = Model {
    id: "rorem-mixed-fp16",
    name: "RORem-mixed (Li et al.), fp16, ONNX export by greycard",
    purpose: "the generative remove: what was behind what it removes, on the GPU",
    kind: Kind::Remove,
    source: "RORem (Li et al., CVPR 2025), https://github.com/leeruibin/RORem and https://huggingface.co/LetsThink/RORem (revision 22d02de), a fine-tune of https://huggingface.co/diffusers/stable-diffusion-xl-1.0-inpainting-0.1; exported by https://github.com/jessolmstead/greycard and published at https://huggingface.co/jessolmstead/greycard-rorem",
    license: License {
        name: "CreativeML Open RAIL++-M",
        url: "https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0/blob/main/LICENSE.md",
    },
    modified: Some(Modified {
        what: "the UNet traced in fp32 at opset 17 with fixed shapes and converted to fp16, Resize's scales put back to fp32 after the conversion, and conv_in padded from 9 input channels to 12 with zero weights (WebGPU's Conv answers wrong for 9); the VAE's encoder (to the latent mean) and decoder exported the same way at fixed 512 and 1024; and the empty prompt run once through the two text encoders, the embeddings kept as constants. The weights are otherwise untouched.",
        notice: ROREM_LICENSE,
    }),
    beside: None,
    files: &[
        File {
            name: "unet-1024.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/unet-1024.onnx",
            bytes: 2_521_003,
            sha256: "d81aed3cc00059e60e7c476be8aa679a9c78e3872cc73848bdd01b02c4b5fdf2",
        },
        File {
            name: "unet-512.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/unet-512.onnx",
            bytes: 2_520_999,
            sha256: "0cfff605ed573a5695ccee47b91fec586b03464f421c8ceb37834db2218e9796",
        },
        File {
            name: "unet.onnx_data",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/unet.onnx_data",
            bytes: 5_134_931_840,
            sha256: "3c883667b7e45d131d0d45d1339e28d38dfa3c210a3258f2afb637e58cfe50a5",
        },
        File {
            name: "vae-encoder-512.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/vae-encoder-512.onnx",
            bytes: 68_427_415,
            sha256: "0d5368ce83a6a6a5cdcac5ffbb082f5102b9557441e7df8436949a0648290ca1",
        },
        File {
            name: "vae-encoder-1024.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/vae-encoder-1024.onnx",
            bytes: 68_427_415,
            sha256: "8175c93cb33d553325ce940be504a61adca76ec0fbe1ed41c8e5bc46402044e6",
        },
        File {
            name: "vae-decoder-512.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/vae-decoder-512.onnx",
            bytes: 99_084_062,
            sha256: "2acf1e075627ec41e68a243f048a5fd0bcee57548dc3b41eef4e5d101b2d8e6a",
        },
        File {
            name: "vae-decoder-1024.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/vae-decoder-1024.onnx",
            bytes: 99_084_064,
            sha256: "25bcb399f90e732cac2fa8d28c15b61acf2872f095737c870df99160b34e1a7f",
        },
        File {
            name: "prompt_embeds.f16",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/prompt_embeds.f16",
            bytes: 315_392,
            sha256: "739efee6b5c6deb2c4ecf3d1bf8908242e9e1a5b27ae8896d16fc904873b2eb0",
        },
        File {
            name: "text_embeds.f16",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/text_embeds.f16",
            bytes: 2_560,
            sha256: "c2e5c4dff874db93dc53e5cc78d9c3fb3789f1342738729eb755c9fe5a2b82fa",
        },
        File {
            name: "time_ids.f16",
            url: "https://huggingface.co/jessolmstead/greycard-rorem/resolve/1d63598ef6ff2d1a08ffb0a7b8eb6aa5cd563896/time_ids.f16",
            bytes: 12,
            sha256: "4c84e226abda27b53afd64b62938667278fc0d8b0babc9bbb0c384b49cde554c",
        },
    ],
};

/// RORem-mixed distilled to four steps by greycard: an LCM LoRA
/// (rank 64) trained from [`REMOVE`] at 1024 on the empty prompt, as
/// low-rank branches beside the UNet's own weights rather than fused
/// into them, so it adds 390 MB and not a second UNet. Its two graphs
/// are [`REMOVE`]'s UNet with the branches added, over [`REMOVE`]'s
/// `unet.onnx_data` and its own `unet-lora.onnx_data`, both named by
/// file, so its files sit in [`REMOVE`]'s directory and it runs only
/// beside it, with its prompt constants. See `remove::Steps`.
pub const REMOVE_FAST: Model = Model {
    id: "rorem-mixed-fast-fp16",
    name: "RORem-mixed, distilled to four steps by greycard (LCM LoRA), fp16, ONNX export by greycard",
    purpose: "the generative remove in four steps: quicker, rougher on large areas",
    kind: Kind::Remove,
    source: "an LCM LoRA distilled from RORem-mixed (Li et al., CVPR 2025, https://huggingface.co/LetsThink/RORem) by https://github.com/jessolmstead/greycard, after Latent Consistency Models (Luo et al., 2023); published at https://huggingface.co/jessolmstead/greycard-rorem-fast",
    license: License {
        name: "CreativeML Open RAIL++-M",
        url: "https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0/blob/main/LICENSE.md",
    },
    modified: Some(Modified {
        what: "a LoRA of rank 64 trained by latent consistency distillation from the RORem-mixed UNet at 1024 on the empty prompt, kept as fp16 low-rank branches added to the RORem UNet graphs of the greycard export (the same tracing, fixed shapes, and padded conv_in) at 512 and 1024; the base weights are untouched and not included.",
        notice: ROREM_LICENSE,
    }),
    beside: Some(REMOVE.id),
    files: &[
        File {
            name: "unet-lcm-1024.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-rorem-fast/resolve/b3551ec94e811043db42dae7ee9fdb11a9e6dc49/unet-lcm-1024.onnx",
            bytes: 3_419_476,
            sha256: "0b5320148e08fc354f2b4e6b1f2f1927d8fb3c8bf2f522188db193d3ad90f4f2",
        },
        File {
            name: "unet-lcm-512.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-rorem-fast/resolve/b3551ec94e811043db42dae7ee9fdb11a9e6dc49/unet-lcm-512.onnx",
            bytes: 3_419_472,
            sha256: "c12747ce96160ec6ad0c89a941fc70452ad8784d563594183a18a5cb905bfc62",
        },
        File {
            name: "unet-lora.onnx_data",
            url: "https://huggingface.co/jessolmstead/greycard-rorem-fast/resolve/b3551ec94e811043db42dae7ee9fdb11a9e6dc49/unet-lora.onnx_data",
            bytes: 393_502_720,
            sha256: "2beaa20d700c59e191e51fd1d9a0698110a9354c6ec16b7c570ba96e7bff6d33",
        },
    ],
};

/// A file a store once fetched for a model this build no longer
/// uses, in that model's directory: the store removes it when opened,
/// when its name, size, and hash are the ones listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retired {
    /// The retired model's id, its directory in the store.
    pub dir: &'static str,
    pub file: File,
}

/// The files no model uses any more.
pub const RETIRED: &[Retired] = &[Retired {
    // Carve's fixed 512 export of big-lama, the fill until FILL.
    dir: "big-lama-carve-fp32",
    file: File {
        name: "lama_fp32.onnx",
        url: "https://huggingface.co/Carve/LaMa-ONNX/resolve/c3c0c9e468934d62e79c329e35d82dd09ff8c444/lama_fp32.onnx",
        bytes: 208_044_816,
        sha256: "1faef5301d78db7dda502fe59966957ec4b79dd64e16f03ed96913c7a4eb68d6",
    },
}];

const DENOISE_LICENSE: License = License {
    name: "GPL-3.0-or-later",
    url: "https://www.gnu.org/licenses/gpl-3.0.html",
};
const DENOISE_SOURCE: &str = "https://github.com/jessolmstead/greycard (tools/denoise) and https://huggingface.co/jessolmstead/greycard-denoise";

/// greycard's raw-domain denoiser, the speed tier: v19, 1.2 M
/// parameters, about a second of network on a 24 MP frame.
pub const DENOISE_FAST: Model = Model {
    id: "greycard-denoise-fast-v19",
    name: "greycard denoise, fast (v19)",
    purpose: "learned denoise and demosaic, the speed tier",
    kind: Kind::Denoise,
    source: DENOISE_SOURCE,
    license: DENOISE_LICENSE,
    modified: None,
    beside: None,
    files: &[File {
        name: "denoise-v19.onnx",
        url: "https://huggingface.co/jessolmstead/greycard-denoise/resolve/0b468a819b7eb3e40280b52d1475713bff3d373b/denoise-v19.onnx",
        bytes: 4_932_834,
        sha256: "319d024a39d3e31c95e99c91bb5c089691707cbf13f4f077c1c6e49d10235c49",
    }],
};

/// The middle tier: v15, 2.3 M parameters, about two seconds.
pub const DENOISE_BALANCED: Model = Model {
    id: "greycard-denoise-balanced-v15",
    name: "greycard denoise, balanced (v15)",
    purpose: "learned denoise and demosaic, the middle tier",
    kind: Kind::Denoise,
    source: DENOISE_SOURCE,
    license: DENOISE_LICENSE,
    modified: None,
    beside: None,
    files: &[File {
        name: "denoise-v15.onnx",
        url: "https://huggingface.co/jessolmstead/greycard-denoise/resolve/0b468a819b7eb3e40280b52d1475713bff3d373b/denoise-v15.onnx",
        bytes: 9_037_296,
        sha256: "f5845119e0b0ee63c57aad38129aed1c8925e60ec9b7838c6b7a0fa23a84a546",
    }],
};

/// The quality tier: v20, 5.3 M parameters, about three seconds.
pub const DENOISE_BEST: Model = Model {
    id: "greycard-denoise-best-v20",
    name: "greycard denoise, best (v20)",
    purpose: "learned denoise and demosaic, the quality tier",
    kind: Kind::Denoise,
    source: DENOISE_SOURCE,
    license: DENOISE_LICENSE,
    modified: None,
    beside: None,
    files: &[File {
        name: "denoise-v20.onnx",
        url: "https://huggingface.co/jessolmstead/greycard-denoise/resolve/0b468a819b7eb3e40280b52d1475713bff3d373b/denoise-v20.onnx",
        bytes: 20_297_204,
        sha256: "c20aed71a45b2a984570e09d8456c54ce8eff43a334b54c7ebb480c21518f9be",
    }],
};

/// The URL of an X-Trans tier's file `name`, published beside the
/// Bayer tiers', at the commit of their upload.
macro_rules! xtrans_url {
    ($name:literal) => {
        concat!(
            "https://huggingface.co/jessolmstead/greycard-denoise/resolve/",
            "39bced6dec9a9d61ff07b888d55c814fa3cc9064/",
            $name
        )
    };
}

/// greycard's denoiser for Fujifilm's 6x6 X-Trans mosaic, the speed
/// tier: v19's shape, warm-started from it, the mosaic at full
/// resolution in (see [`crate::denoise`]). 1.2 M parameters.
pub const DENOISE_XTRANS_FAST: Model = Model {
    id: "greycard-denoise-xtrans-fast-1",
    name: "greycard denoise for X-Trans, fast (xtrans-fast-1)",
    purpose: "learned denoise and demosaic on X-Trans, the speed tier",
    kind: Kind::Denoise,
    source: DENOISE_SOURCE,
    license: DENOISE_LICENSE,
    modified: None,
    beside: None,
    files: &[File {
        name: "xtrans-fast.onnx",
        url: xtrans_url!("xtrans-fast.onnx"),
        bytes: 4_959_937,
        sha256: "ee4100d7899ee523b73b4c1dcc874455d088969ef04484f3c6f7b3fd34a0138f",
    }],
};

/// The X-Trans middle tier: v15's shape, 2.3 M parameters.
pub const DENOISE_XTRANS_BALANCED: Model = Model {
    id: "greycard-denoise-xtrans-balanced-1",
    name: "greycard denoise for X-Trans, balanced (xtrans-balanced-1)",
    purpose: "learned denoise and demosaic on X-Trans, the middle tier",
    kind: Kind::Denoise,
    source: DENOISE_SOURCE,
    license: DENOISE_LICENSE,
    modified: None,
    beside: None,
    files: &[File {
        name: "xtrans-balanced.onnx",
        url: xtrans_url!("xtrans-balanced.onnx"),
        bytes: 9_071_315,
        sha256: "4e171a34abda0cfd2db683138e8b459b9ce3227b2ab494a361a4cf10cb271ed5",
    }],
};

/// The X-Trans quality tier: v20's shape, 5.1 M parameters.
pub const DENOISE_XTRANS_BEST: Model = Model {
    id: "greycard-denoise-xtrans-best-1",
    name: "greycard denoise for X-Trans, best (xtrans-best-1)",
    purpose: "learned denoise and demosaic on X-Trans, the quality tier",
    kind: Kind::Denoise,
    source: DENOISE_SOURCE,
    license: DENOISE_LICENSE,
    modified: None,
    beside: None,
    files: &[File {
        name: "xtrans-best.onnx",
        url: xtrans_url!("xtrans-best.onnx"),
        bytes: 20_345_043,
        sha256: "3b483e25841561db314c9f864df3c6179271a9c278f18bdf83e25d9ac02654f0",
    }],
};

/// The fp16 copies of the denoiser tiers, which Core ML runs 1.4 to
/// 2.5 times quicker on an M5 and within 0.01 stops of the fp32 file
/// but in the deepest shadows (§481, §489). Made from the fp32 files
/// by `tools/denoise/fp16.py`. A tier retired must list its fp16 file
/// in [`RETIRED`] too, or it stays in the store.
const CORE_ML_FILES: &[(&str, File)] = &[
    (
        DENOISE_FAST.id,
        File {
            name: "denoise-v19-fp16.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-denoise/resolve/0b468a819b7eb3e40280b52d1475713bff3d373b/denoise-v19-fp16.onnx",
            bytes: 2_476_627,
            sha256: "a7b6df9f9e61cdb81c8a2413cf001e2d0a49f3c9c3645e97b28232f48b554b54",
        },
    ),
    (
        DENOISE_BALANCED.id,
        File {
            name: "denoise-v15-fp16.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-denoise/resolve/0b468a819b7eb3e40280b52d1475713bff3d373b/denoise-v15-fp16.onnx",
            bytes: 4_528_894,
            sha256: "53b96629dd6185e6a02f9fcab97e569a73bc1056a198bd2cdc466b128f3e214c",
        },
    ),
    (
        DENOISE_BEST.id,
        File {
            name: "denoise-v20-fp16.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-denoise/resolve/0b468a819b7eb3e40280b52d1475713bff3d373b/denoise-v20-fp16.onnx",
            bytes: 10_158_848,
            sha256: "bf9f584ba6a30114dd9df74854cadf0125ce760e39251d30835312a4c81f4dd7",
        },
    ),
    // Depth's fp16 copy, made by `tools/ai/da3_export.py` with the
    // fp32 file: within 2e-3 of torch's depth (fp32 within 1e-5).
    (
        DEPTH.id,
        File {
            name: "da3-metric-large-fp16.onnx",
            url: "https://huggingface.co/jessolmstead/greycard-depth/resolve/fedb379df51d0304b50b4c7b77a5fa878346ebbb/da3-metric-large-fp16.onnx",
            bytes: 668_991_570,
            sha256: "4fd4ca1ddc9f28f553dfc9787845e98d7b4b60e4029c0bbe8d76bf561b43bb4b",
        },
    ),
];

/// The file Core ML opens in place of `model`'s own, where it has one:
/// kept in the model's directory but not one of its [`Model::files`],
/// so a store without it still has the model and every other provider
/// keeps the model's own file. The store fetches it alone
/// ([`crate::Store::fetch_core_ml`]), which the editor and the CLI do
/// after the model on a Mac.
pub fn core_ml_file(model: &Model) -> Option<&'static File> {
    CORE_ML_FILES
        .iter()
        .find(|(id, _)| *id == model.id)
        .map(|(_, file)| file)
}

pub const MODELS: &[Model] = &[
    SUBJECT,
    SUBJECT_WEBGPU,
    SAM,
    SAM_LARGE,
    SAM3,
    SKY,
    FILL,
    DENOISE_FAST,
    DENOISE_BALANCED,
    DENOISE_BEST,
    REMOVE,
    REMOVE_FAST,
    DENOISE_XTRANS_FAST,
    DENOISE_XTRANS_BALANCED,
    DENOISE_XTRANS_BEST,
    DEPTH,
];

/// The denoiser's tiers by the names an edit and the CLI use: the
/// Bayer networks, what a tier is on any 2x2 mosaic.
pub const DENOISERS: &[(&str, &Model)] = &[
    ("fast", &DENOISE_FAST),
    ("balanced", &DENOISE_BALANCED),
    ("best", &DENOISE_BEST),
];

/// The same tiers on Fujifilm's 6x6 X-Trans mosaic, whose network is
/// its own ([`crate::denoise`]): an edit names the tier, and the
/// frame's mosaic picks the network.
pub const XTRANS_DENOISERS: &[(&str, &Model)] = &[
    ("fast", &DENOISE_XTRANS_FAST),
    ("balanced", &DENOISE_XTRANS_BALANCED),
    ("best", &DENOISE_XTRANS_BEST),
];

/// The denoiser tier called `name`, if there is one: its Bayer network.
pub fn denoiser(name: &str) -> Option<&'static Model> {
    DENOISERS.iter().find(|(n, _)| *n == name).map(|(_, m)| *m)
}

/// The tier called `name` for a frame's mosaic: its X-Trans network
/// where `xtrans`, else its Bayer one ([`denoiser`]).
pub fn denoiser_for(name: &str, xtrans: bool) -> Option<&'static Model> {
    let tiers = if xtrans { XTRANS_DENOISERS } else { DENOISERS };
    tiers.iter().find(|(n, _)| *n == name).map(|(_, m)| *m)
}

/// The tier `model` is, on the other mosaic where asked: `model`'s
/// tier's X-Trans network where `xtrans`, its Bayer one where not;
/// `model` itself where it is no tier.
pub fn for_mosaic(model: &'static Model, xtrans: bool) -> &'static Model {
    tier_of(model)
        .and_then(|t| denoiser_for(t, xtrans))
        .unwrap_or(model)
}

/// Whether `model` is an X-Trans tier, whose network takes the 6x6
/// mosaic at full resolution rather than a packed 2x2 one.
pub fn takes_xtrans(model: &Model) -> bool {
    XTRANS_DENOISERS.iter().any(|(_, m)| m.id == model.id)
}

/// The registered model with this id, if there is one.
pub fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().chain(UNLISTED).find(|m| m.id == id)
}

/// Models found by [`model`] but not in [`MODELS`], so not in a
/// listing or in what `greycard models --fetch all` brings: one whose
/// files are not on their host yet. None now. Its store directory is
/// found as any model's, so a store it was put in by hand
/// (`GREYCARD_MODELS` for the model tests) loads it.
pub const UNLISTED: &[Model] = &[];

/// ONNX Runtime as Microsoft publishes it, for a processor the one
/// greycard ships cannot run on, or a platform greycard ships none
/// for: Microsoft's NuGet package, fetched on first use as a model is,
/// from which the store keeps this platform's library and the files
/// that go with it. CPU only (Microsoft's builds carry no WebGPU), with
/// the faster kernels chosen at run time, so the x86-64 builds run on
/// any 64-bit Intel or AMD processor. The version is the one `ort`
/// binds and greycard's own library is made from (pyke's `ms@1.28.0`),
/// so either answers the same API.
///
/// Also a provider ONNX Runtime loads as a plugin, fetched and kept the
/// same way: Intel's OpenVINO provider, for an Intel NPU
/// ([`openvino_npu`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Runtime {
    /// Stable, also the store directory: changes when the library does.
    pub id: &'static str,
    pub name: &'static str,
    /// What it is for, for a listing and the note beside the files:
    /// "the models on ...".
    pub purpose: &'static str,
    /// Who published the archive, for the note: the files are kept as
    /// they published them.
    pub publisher: &'static str,
    /// The package the archive is.
    pub source: &'static str,
    pub license: License,
    /// The license's text as the archive carries it, for the note.
    pub notice: &'static str,
    /// The archive as published, a zip: its name, URL, size and hash.
    pub archive: File,
    /// The library, kept as [`crate::runtime::LIBRARY`] is named; for a
    /// plugin, the library ONNX Runtime registers.
    pub library: Member,
    /// The files kept beside it: the license and the third-party
    /// notices, which go with every copy of the library, and for a
    /// plugin the libraries it loads from its own folder.
    pub kept: &'static [Member],
}

/// One file inside a runtime's archive that the store keeps: its path
/// in the archive, the name it keeps, and its size and hash, checked
/// as it is taken out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub path: &'static str,
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

impl Runtime {
    /// What is kept once it is unpacked: the library and the files
    /// beside it.
    pub fn bytes(&self) -> u64 {
        self.members().map(|m| m.bytes).sum()
    }

    /// Every member taken out of the archive, the library first.
    pub fn members(&self) -> impl Iterator<Item = &Member> {
        std::iter::once(&self.library).chain(self.kept)
    }

    /// The note written beside the files.
    pub fn license_note(&self) -> String {
        let members: Vec<String> = self
            .members()
            .map(|m| {
                format!(
                    "  {} ({} bytes, sha256 {})\n    {} in the archive",
                    m.name, m.bytes, m.sha256, m.path
                )
            })
            .collect();
        format!(
            "{name}\n\nLicense: {lic} <{licurl}>\nSource: {source}\n\nFrom {archive} ({bytes} bytes, sha256 {sha})\n  {url}\n\nFiles:\n{members}\n\nDownloaded by greycard and kept as {publisher} published it, to run {purpose}. greycard does not redistribute these files. The license:\n\n{notice}",
            name = self.name,
            purpose = self.purpose,
            publisher = self.publisher,
            lic = self.license.name,
            licurl = self.license.url,
            source = self.source,
            archive = self.archive.name,
            bytes = self.archive.bytes,
            sha = self.archive.sha256,
            url = self.archive.url,
            members = members.join("\n"),
            notice = self.notice,
        )
    }
}

/// ONNX Runtime's license, as Microsoft's package carries it (`LICENSE`
/// at its top, with CRLF line ends, which its pinned hash is of).
const ONNXRUNTIME_LICENSE: &str = "MIT License

Copyright (c) Microsoft Corporation

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
";

/// Microsoft's NuGet package of ONNX Runtime 1.28.0, a zip holding the
/// library for every platform: the one archive all three runtimes are
/// taken from. Its libraries are byte for byte those of Microsoft's
/// per-platform release archives, which the GitHub repository they
/// were published in no longer serves. It is larger than any one of
/// them (139 MB against 9 MB for Linux and 79 MB for Windows), but
/// only this platform's library, the license, and the notices are
/// kept, and the archive is removed once they are out.
const ONNXRUNTIME_NUPKG: File = File {
    name: "microsoft.ml.onnxruntime.1.28.0.nupkg",
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.28.0/microsoft.ml.onnxruntime.1.28.0.nupkg",
    bytes: 139_145_017,
    sha256: "769d1d3ea8ab6cd69f737c9dd4d4462aa4ad0ccfa106eaf506efc40d7bead5db",
};

const ONNXRUNTIME_SOURCE: &str = "https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.28.0";
const ONNXRUNTIME_MIT: License = License {
    name: "MIT",
    url: "https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.28.0/License",
};

/// The license and the third-party notices, at the package's top, the
/// same for every platform.
const ONNXRUNTIME_KEPT: &[Member] = &[
    Member {
        path: "LICENSE",
        name: "LICENSE",
        bytes: 1_094,
        sha256: "c250d6278f0b47a6439fb7592b08b58a55eb9f535aa49a1db63211c3f982b674",
    },
    Member {
        path: "ThirdPartyNotices.txt",
        name: "ThirdPartyNotices.txt",
        bytes: 331_175,
        sha256: "fb0af774b4d7cffc5b9d046f2aaeade2f37df2f80abf8033c95dfffcc77a8866",
    },
];

/// Microsoft's ONNX Runtime 1.28.0 for Linux on x86-64, glibc 2.27 or
/// later. Nothing else in the package's `linux-x64` is wanted: the
/// providers' shared library is for the CUDA and TensorRT plugins,
/// which this build does not use. The id is the one it had when it came
/// from the release's tgz, as the library is the same.
pub const ONNXRUNTIME_CPU_LINUX_X64: Runtime = Runtime {
    id: "onnxruntime-1.28.0-cpu-linux-x64",
    name: "ONNX Runtime 1.28.0 by Microsoft, for the CPU",
    purpose: "the models on a processor greycard's own ONNX Runtime cannot run on (one without AVX2)",
    publisher: "Microsoft",
    source: ONNXRUNTIME_SOURCE,
    license: ONNXRUNTIME_MIT,
    notice: ONNXRUNTIME_LICENSE,
    archive: ONNXRUNTIME_NUPKG,
    library: Member {
        path: "runtimes/linux-x64/native/libonnxruntime.so",
        name: "libonnxruntime.so",
        bytes: 24_268_848,
        sha256: "1461ef7cc3d9e49982591721683cc3e3a55580aeca9a5254e7aac47b75ee4bab",
    },
    kept: ONNXRUNTIME_KEPT,
};

/// The same for Windows on x86-64. `onnxruntime.dll` needs nothing but
/// the system's own DLLs and the C++ runtime greycard's package
/// already ships.
pub const ONNXRUNTIME_CPU_WINDOWS_X64: Runtime = Runtime {
    id: "onnxruntime-1.28.0-cpu-windows-x64",
    name: "ONNX Runtime 1.28.0 by Microsoft, for the CPU",
    purpose: "the models on a processor greycard's own ONNX Runtime cannot run on (one without AVX2)",
    publisher: "Microsoft",
    source: ONNXRUNTIME_SOURCE,
    license: ONNXRUNTIME_MIT,
    notice: ONNXRUNTIME_LICENSE,
    archive: ONNXRUNTIME_NUPKG,
    library: Member {
        path: "runtimes/win-x64/native/onnxruntime.dll",
        name: "onnxruntime.dll",
        bytes: 15_809_848,
        sha256: "18370c375f07357fa5874344a9d9ac17e6b6fe1eb18b1dd209d79483b4470257",
    },
    kept: ONNXRUNTIME_KEPT,
};

/// The same for Windows on ARM64, where greycard ships no ONNX
/// Runtime at all: pyke's one build for that target carries DirectML,
/// which greycard does not use, and none carries WebGPU, so there is
/// nothing to make greycard's own from, and this is the only one the
/// models run on there.
pub const ONNXRUNTIME_CPU_WINDOWS_ARM64: Runtime = Runtime {
    id: "onnxruntime-1.28.0-cpu-windows-arm64",
    name: "ONNX Runtime 1.28.0 by Microsoft, for the CPU",
    purpose: "the models on Windows on ARM, which greycard ships no ONNX Runtime of its own for",
    publisher: "Microsoft",
    source: ONNXRUNTIME_SOURCE,
    license: ONNXRUNTIME_MIT,
    notice: ONNXRUNTIME_LICENSE,
    archive: ONNXRUNTIME_NUPKG,
    library: Member {
        path: "runtimes/win-arm64/native/onnxruntime.dll",
        name: "onnxruntime.dll",
        bytes: 15_895_904,
        sha256: "102342326311ad62879b808840b4e3fd1372c41d8c871b59536d89a3c64d53f2",
    },
    kept: ONNXRUNTIME_KEPT,
};

/// Every CPU-only runtime the registry knows, whatever this build is.
pub const RUNTIMES: &[Runtime] = &[
    ONNXRUNTIME_CPU_LINUX_X64,
    ONNXRUNTIME_CPU_WINDOWS_X64,
    ONNXRUNTIME_CPU_WINDOWS_ARM64,
];

/// The CPU-only runtime for this build's platform: on Linux and
/// Windows on x86-64, where the one greycard ships may not run, and on
/// Windows on ARM64, where greycard ships none. None on a Mac, whose
/// package carries a library that runs on every Mac it is for: on
/// Apple silicon, made from pyke's build, and on an Intel one, our own
/// from Microsoft's source, built for plain x86-64 (Microsoft's last
/// Intel Mac release is 1.23.2, older than the API `ort` binds). None
/// on Linux on ARM64 either, whose package carries a CPU-only library
/// made from pyke's build for it.
pub fn cpu_runtime() -> Option<&'static Runtime> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some(&ONNXRUNTIME_CPU_LINUX_X64)
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some(&ONNXRUNTIME_CPU_WINDOWS_X64)
    } else if cfg!(all(windows, target_arch = "aarch64")) {
        Some(&ONNXRUNTIME_CPU_WINDOWS_ARM64)
    } else {
        None
    }
}

/// The runtime with this id, if the registry has one.
pub fn runtime(id: &str) -> Option<&'static Runtime> {
    RUNTIMES.iter().find(|r| r.id == id)
}

/// Intel's wheel of its OpenVINO provider for Windows on x86-64, as
/// PyPI serves it. 78 MB, of which the five libraries the NPU needs,
/// 34 MB, are kept, and the wheel is removed once they are out. Its
/// libraries are signed by Intel after the wheel's own `RECORD` was
/// written, so their sizes and hashes here are of the files as the
/// wheel carries them, not as its `RECORD` lists them.
const OPENVINO_WHEEL_WINDOWS_X64: File = File {
    name: "onnxruntime_ep_openvino-1.9.0-py3-none-win_amd64.whl",
    url: "https://files.pythonhosted.org/packages/56/6f/b841c536a08957bbad08690eb96de434cb2f73d0aa23a11cb9a394aea290/onnxruntime_ep_openvino-1.9.0-py3-none-win_amd64.whl",
    bytes: 77_716_817,
    sha256: "b972a7f4f8fe1221b51aab8b4caf05b64a88e281e78455357b116eae0d44ddd2",
};

/// What the note says of the plugin's license. The wheel carries no
/// copy of it, only its name in the metadata.
const OPENVINO_NOTICE: &str = "MIT, as the package's metadata declares it (\"License: MIT\"); the \
package carries no copy of its text. The programs it bundles, OpenVINO among them under the \
Apache License 2.0, and their notices are in third-party-programs.txt beside this note, as Intel \
ships it.";

/// Intel's OpenVINO execution provider for ONNX Runtime 1.9.0, the
/// plugin Intel publishes for ONNX Runtime 1.23 and later, on Windows
/// on x86-64: what the denoiser runs on an Intel NPU through. Of the
/// wheel, the plugin and the libraries it loads for the NPU are kept:
/// OpenVINO, its NPU plugin, its ONNX reader, and TBB, with the
/// manifest Windows finds them beside the plugin by. The NPU's own
/// compiler, 101 MB, is not: the NPU driver carries one, which OpenVINO
/// uses. Nor are its CPU and GPU plugins: greycard runs the CPU and the
/// GPU through ONNX Runtime's own providers.
pub const OPENVINO_NPU_WINDOWS_X64: Runtime = Runtime {
    id: "onnxruntime-ep-openvino-1.9.0-npu-windows-x64",
    name: "OpenVINO Execution Provider 1.9.0 by Intel, for the NPU",
    purpose: "the denoiser on an Intel NPU",
    publisher: "Intel",
    source: "https://pypi.org/project/onnxruntime-ep-openvino/1.9.0/",
    license: License {
        name: "MIT",
        url: "https://pypi.org/project/onnxruntime-ep-openvino/1.9.0/",
    },
    notice: OPENVINO_NOTICE,
    archive: OPENVINO_WHEEL_WINDOWS_X64,
    library: Member {
        path: "onnxruntime_ep_openvino/onnxruntime_providers_openvino_plugin.dll",
        name: "onnxruntime_providers_openvino_plugin.dll",
        bytes: 1_779_992,
        sha256: "fb9a21f0d5def1ae3afc3f7feaa86dc22a6049a684aa79353b0a24d811244ef7",
    },
    kept: &[
        Member {
            path: "onnxruntime_ep_openvino/openvino.dll",
            name: "openvino.dll",
            bytes: 17_249_048,
            sha256: "54dc9565f75d5754bca9ea308d03e488a420c470f1edd9423d51327acf82329d",
        },
        Member {
            path: "onnxruntime_ep_openvino/openvino_intel_npu_plugin.dll",
            name: "openvino_intel_npu_plugin.dll",
            bytes: 9_345_816,
            sha256: "16863697c8cd558f83afb01601527207c063f31ff5f0b47d1e9f0612d7688b16",
        },
        Member {
            path: "onnxruntime_ep_openvino/openvino_onnx_frontend.dll",
            name: "openvino_onnx_frontend.dll",
            bytes: 5_603_096,
            sha256: "e63edde40f14ae8130f68853bd860181f34904a84e53f35800126ec70831d3dc",
        },
        Member {
            path: "onnxruntime_ep_openvino/tbb12.dll",
            name: "tbb12.dll",
            bytes: 439_064,
            sha256: "7efb9136264023825093a3142c66eaf9270dea1aea6627ef35f94e8427a6fe34",
        },
        Member {
            path: "onnxruntime_ep_openvino/openvino_runtime.manifest",
            name: "openvino_runtime.manifest",
            bytes: 1_287,
            sha256: "94672a8154f0d279663b63e88b737dff184402a5a493d17c6aa67ae200c058de",
        },
        Member {
            path: "onnxruntime_ep_openvino/third-party-programs.txt",
            name: "third-party-programs.txt",
            bytes: 13_789,
            sha256: "32b1b5ff9693ee3b4a35caa9c73581a5390b4513ba8b87d5a79f463c2af91a06",
        },
    ],
};

/// Intel's OpenVINO provider for this build's platform, for an Intel
/// NPU: on Windows on x86-64. None elsewhere yet: Intel's Linux wheel
/// needs the NPU's user-space driver beside it and has not been tried.
pub fn openvino_npu() -> Option<&'static Runtime> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some(&OPENVINO_NPU_WINDOWS_X64)
    } else {
        None
    }
}

/// Every provider the registry knows that ONNX Runtime loads as a
/// plugin, whatever this build is: Intel's OpenVINO provider. With
/// [`RUNTIMES`], the runtimes' folders the part sweep looks in
/// ([`crate::store::Store::sweep_parts`]).
pub const PLUGINS: &[Runtime] = &[OPENVINO_NPU_WINDOWS_X64];

/// The runtimes this build's platform may keep in the store, fetched or
/// not: the CPU-only runtime ([`cpu_runtime`]) and Intel's provider
/// ([`openvino_npu`]). What a move of the store carries, its fetches
/// held off meanwhile.
pub fn kept_runtimes() -> impl Iterator<Item = &'static Runtime> {
    cpu_runtime().into_iter().chain(openvino_npu())
}

/// The denoiser tier a model is, if it is one, on either mosaic.
pub fn tier_of(model: &Model) -> Option<&'static str> {
    DENOISERS
        .iter()
        .chain(XTRANS_DENOISERS)
        .find(|(_, m)| m.id == model.id)
        .map(|(n, _)| *n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HF: &str = "https://huggingface.co";

    #[test]
    fn the_registry_is_well_formed() {
        let mut ids = std::collections::HashSet::new();
        for m in MODELS.iter().chain(UNLISTED) {
            assert!(ids.insert(m.id), "duplicate id {}", m.id);
            assert!(!m.files.is_empty());
            for f in m.files {
                assert!(f.url.starts_with(HF), "{} is not on the model host", f.url);
                assert!(
                    f.url.ends_with(f.name),
                    "{} must keep its name {}",
                    f.url,
                    f.name
                );
                assert_eq!(f.sha256.len(), 64);
                assert!(
                    f.sha256
                        .chars()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                );
                assert!(f.bytes > 0);
            }
            assert!(m.license.url.starts_with("https://"));
            if let Some(modified) = m.modified {
                assert!(
                    !modified.what.is_empty(),
                    "{} says nothing of what changed",
                    m.id
                );
                assert!(
                    modified.notice.contains("Copyright"),
                    "{} carries no copyright notice",
                    m.id
                );
            }
            assert!(!m.purpose.is_empty(), "{} says nothing it is for", m.id);
            assert_eq!(model(m.id), Some(m), "{} is not found by its id", m.id);
        }
        assert!(model("no-such-model").is_none());
    }

    /// Every file on Hugging Face is fetched from a commit, never a
    /// branch: `resolve/<40 hex>/`, so a later upload cannot change
    /// what a release fetches.
    #[test]
    fn every_hugging_face_url_names_a_commit() {
        let files = MODELS
            .iter()
            .chain(UNLISTED)
            .flat_map(|m| m.files.iter())
            .chain(CORE_ML_FILES.iter().map(|(_, f)| f))
            .chain(RETIRED.iter().map(|r| &r.file));
        let mut n = 0;
        for f in files {
            let Some(rest) = f.url.strip_prefix("https://huggingface.co/") else {
                continue;
            };
            let parts: Vec<&str> = rest.splitn(5, '/').collect();
            assert_eq!(parts.len(), 5, "{}", f.url);
            assert_eq!(parts[2], "resolve", "{}", f.url);
            let rev = parts[3];
            assert!(
                rev.len() == 40
                    && rev
                        .chars()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "{} names {rev}, not a commit",
                f.url
            );
            n += 1;
        }
        assert!(n > 0);
    }

    #[test]
    fn the_denoiser_tiers_are_in_the_registry() {
        for (name, model) in DENOISERS {
            assert_eq!(denoiser(name).map(|m| m.id), Some(model.id));
            assert!(
                MODELS.iter().any(|m| m.id == model.id),
                "{name} not in MODELS"
            );
            assert_eq!(model.files.len(), 1, "a denoiser is one file");
            assert_eq!(tier_of(model), Some(*name));
        }
        assert!(tier_of(&SUBJECT).is_none());
        assert!(denoiser("off").is_none());
    }

    /// Each tier has an X-Trans network of its own under the same name,
    /// in a store directory of its own, published beside the Bayer
    /// tiers.
    #[test]
    fn each_tier_has_an_xtrans_network_of_its_own() {
        let bayer_dir = DENOISE_FAST.files[0]
            .url
            .rsplit_once("/resolve/")
            .unwrap()
            .0;
        for ((name, bayer), (x_name, xtrans)) in DENOISERS.iter().zip(XTRANS_DENOISERS) {
            assert_eq!(name, x_name);
            assert_eq!(denoiser_for(name, true).map(|m| m.id), Some(xtrans.id));
            assert_eq!(denoiser_for(name, false).map(|m| m.id), Some(bayer.id));
            assert_eq!(
                denoiser(name).map(|m| m.id),
                Some(bayer.id),
                "a tier is Bayer's"
            );
            assert_eq!(tier_of(xtrans), Some(*name));
            assert!(takes_xtrans(xtrans) && !takes_xtrans(bayer));
            assert_eq!(for_mosaic(bayer, true).id, xtrans.id);
            assert_eq!(for_mosaic(xtrans, false).id, bayer.id);
            assert_eq!(for_mosaic(bayer, false).id, bayer.id);
            assert_eq!(model(xtrans.id), Some(*xtrans), "in MODELS");
            assert_eq!(xtrans.files.len(), 1, "a denoiser is one file");
            assert_ne!(xtrans.dir(), bayer.dir());
            assert!(DENOISERS.iter().all(|(_, m)| m.id != xtrans.id));
            let f = xtrans.files[0];
            assert!(DENOISERS.iter().all(|(_, m)| m.files[0].name != f.name));
            assert_eq!(f.url.rsplit_once("/resolve/").unwrap().0, bayer_dir);
            assert!(
                !f.url.contains("/resolve/0000000000"),
                "{name}: a placeholder commit"
            );
            assert!(core_ml_file(xtrans).is_none(), "no fp16 file yet");
            assert!(xtrans.license_note().contains(f.sha256));
        }
        assert_eq!(for_mosaic(&SKY, true).id, SKY.id, "no tier, no other");
        assert!(!takes_xtrans(&SKY));
    }

    #[test]
    fn each_tier_has_an_fp16_file_beside_its_own() {
        for (name, model) in DENOISERS {
            let f = core_ml_file(model).unwrap_or_else(|| panic!("{name} has no fp16 file"));
            let own = model.files[0];
            assert_eq!(f.name, own.name.replace(".onnx", "-fp16.onnx"));
            assert_eq!(
                f.url.rsplit_once('/').map(|(dir, _)| dir),
                own.url.rsplit_once('/').map(|(dir, _)| dir),
                "{name}'s fp16 file is published beside its own"
            );
            assert!(f.url.ends_with(f.name));
            assert_eq!(f.sha256.len(), 64);
            assert!(f.bytes > 0 && f.bytes < own.bytes);
            assert!(!model.files.contains(f), "not one of the model's own files");
            assert!(model.license_note().contains(f.sha256));
        }
        let others = MODELS
            .iter()
            .chain(UNLISTED)
            .filter(|m| tier_of(m).is_none() && m.id != DEPTH.id && core_ml_file(m).is_some());
        assert_eq!(others.count(), 0, "only the denoisers and Depth have one");
    }

    #[test]
    fn the_note_names_the_license_and_every_file() {
        let note = SAM.license_note();
        assert!(note.contains("Apache-2.0"));
        for f in SAM.files {
            assert!(note.contains(f.name));
            assert!(note.contains(f.sha256));
        }
        assert!(note.contains("does not redistribute"));

        let note = SUBJECT_WEBGPU.license_note();
        assert!(note.contains("MIT"));
        assert!(note.contains("ZhengPeng7/BiRefNet"));
        assert!(note.contains("onnx-community"));
        assert!(note.contains("modified from the original"));
        // MIT wants the copyright line and the permission notice with
        // every copy, not a link to them.
        assert!(note.contains("Copyright (c) 2024 ZhengPeng"));
        assert!(note.contains("The above copyright notice and this permission notice"));
        assert!(!note.contains("does not redistribute"));

        // Apache-2.0 wants the license with every copy.
        let note = FILL.license_note();
        assert!(note.contains("advimman/lama"));
        assert!(note.contains("Copyright [2021] Samsung Research"));
        assert!(note.contains("TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION"));
        assert!(note.contains("matrix products"));
        assert!(note.contains("jessolmstead/greycard-lama"));

        let note = SKY.license_note();
        assert!(note.contains("tue-mps/eomt"));
        assert!(note.contains("Copyright (c) 2025 Mobile Perception Systems Lab at TU/e"));
        assert!(note.contains("The above copyright notice and this permission notice"));
        assert!(note.contains("eomt_export.py"));

        // The SAM License wants a copy of itself with every copy, not
        // a link to it.
        let note = SAM3.license_note();
        assert!(note.contains("SAM License"));
        assert!(note.contains("Copyright (c) Meta Platforms, Inc. and affiliates."));
        assert!(note.contains("you shall provide a copy of this Agreement"));
        assert!(note.contains("Modifications and Amendments"));
        assert!(note.contains("sixteen best queries"));
        for f in SAM3.files {
            assert!(note.contains(f.sha256));
        }
    }

    /// RORem carries SDXL's RAIL++-M, not the Apache-2.0 its card
    /// says: the note names it, holds its text with the use-based
    /// restrictions, and says why, with the training sets the paper
    /// names and every file the fetch brings.
    #[test]
    fn the_remove_note_names_rail_and_every_file() {
        let note = REMOVE.license_note();
        assert!(note.contains("License: CreativeML Open RAIL++-M"));
        assert!(note.contains("CreativeML Open RAIL++-M License dated July 26, 2023"));
        assert!(note.contains("Copyright (c) 2023 Stability AI"));
        assert!(note.contains("Attachment A"));
        assert!(note.contains("Use-based restrictions"));
        assert!(note.contains("fine-tune of Stable Diffusion XL"));
        assert!(note.contains("MuLAn (CC BY-NC-SA 4.0)"));
        assert!(note.contains("DIV2K"));
        assert!(note.contains("leeruibin/RORem"));
        assert!(note.contains("jessolmstead/greycard-rorem"));
        assert!(note.contains("conv_in padded"));
        assert!(!note.contains("does not redistribute"));
        for f in REMOVE.files {
            assert!(
                note.contains(f.name) && note.contains(f.sha256),
                "{}",
                f.name
            );
        }
        // Two UNet graphs over the one data file, a VAE pair at each
        // size, and the three constants: about 5.5 GB in all.
        assert_eq!(REMOVE.files.len(), 10);
        assert!((5.4e9..5.6e9).contains(&(REMOVE.bytes() as f64)));
        // Listed since its files were published, so `--fetch all`
        // brings it: the largest fetch by far.
        assert_eq!(model("rorem-mixed-fp16"), Some(&REMOVE));
        assert!(MODELS.iter().any(|m| m.id == REMOVE.id));
    }

    /// Depth carries Apache-2.0 with its text and copyright line, says
    /// what greycard changed, and names both files; it is listed, and
    /// both files name a commit of their host.
    #[test]
    fn depth_is_listed_and_published() {
        let note = DEPTH.license_note();
        assert!(note.contains("License: Apache-2.0"));
        assert!(note.contains("Copyright 2025 The Depth Anything 3 Team"));
        assert!(note.contains("Copyright (c) 2025 ByteDance Ltd. and/or its affiliates"));
        assert!(note.contains("TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION"));
        assert!(note.contains("DA3METRIC-LARGE (revision 4010e39)"));
        assert!(note.contains("free height and width"));
        let fp16 = core_ml_file(&DEPTH).expect("Depth's fp16 file");
        for f in DEPTH.files.iter().chain([fp16]) {
            assert!(note.contains(f.sha256), "{}", f.name);
            assert!(published(f), "{} is on its host", f.name);
        }
        assert!(fp16.bytes < DEPTH.files[0].bytes);
        assert_eq!(model(DEPTH.id), Some(&DEPTH));
        assert!(MODELS.iter().any(|m| m.id == DEPTH.id));
        assert!(UNLISTED.iter().all(|m| m.id != DEPTH.id));
        for f in MODELS.iter().flat_map(|m| m.files) {
            assert!(published(f), "{} is listed but not published", f.name);
        }
    }

    /// The four-step remove sits in the remove's directory, since its
    /// graphs name `unet.onnx_data`, with a license note of its own
    /// there, and is listed.
    /// Its graphs add the LoRA's branches to the remove's own weights,
    /// read by name from the remove's `unet.onnx_data`: the hash below
    /// is the data file they were built on, so a re-export of the base
    /// must rebuild them too rather than change their weights unseen.
    #[test]
    fn the_fast_remove_sits_beside_the_remove() {
        assert_eq!(REMOVE_FAST.dir(), REMOVE.id);
        assert_eq!(REMOVE.dir(), REMOVE.id);
        assert_eq!(REMOVE.license_file(), "LICENSE.txt");
        assert_eq!(
            REMOVE_FAST.license_file(),
            "LICENSE-rorem-mixed-fast-fp16.txt"
        );
        for f in REMOVE_FAST.files {
            assert!(REMOVE.files.iter().all(|g| g.name != f.name), "{}", f.name);
            assert!(f.url.contains("jessolmstead/greycard-rorem-fast/") && f.url.ends_with(f.name));
        }
        assert!((3.9e8..4.1e8).contains(&(REMOVE_FAST.bytes() as f64)));
        let note = REMOVE_FAST.license_note();
        assert!(note.contains("CreativeML Open RAIL++-M License dated July 26, 2023"));
        assert_eq!(model(REMOVE_FAST.id), Some(&REMOVE_FAST));
        let base = REMOVE
            .files
            .iter()
            .find(|f| f.name == "unet.onnx_data")
            .expect("the remove's UNet data");
        assert_eq!(
            base.sha256,
            "3c883667b7e45d131d0d45d1339e28d38dfa3c210a3258f2afb637e58cfe50a5"
        );
    }

    /// The CPU-only runtimes are Microsoft's own releases of the
    /// version greycard's library is made from, each keeping the
    /// library under the name the decision looks for and the license
    /// that goes with it.
    #[test]
    fn the_runtimes_are_microsofts_and_keep_the_library_and_its_license() {
        let package = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.28.0/";
        let mut ids = std::collections::HashSet::new();
        let mut libraries = std::collections::HashSet::new();
        for r in RUNTIMES {
            assert!(ids.insert(r.id), "duplicate id {}", r.id);
            assert!(model(r.id).is_none(), "{} is also a model's id", r.id);
            assert_eq!(runtime(r.id), Some(r));
            assert!(r.archive.url.starts_with(package), "{}", r.archive.url);
            assert!(r.archive.url.ends_with(r.archive.name));
            assert!(r.archive.name.ends_with(".nupkg"));
            assert!(r.archive.bytes > 0);
            assert!(r.name.contains("1.28.0") && r.id.contains("1.28.0"));
            assert_eq!(r.license.name, "MIT");
            assert!(r.license.url.contains("Microsoft.ML.OnnxRuntime/1.28.0"));
            assert!(r.source.contains("Microsoft.ML.OnnxRuntime/1.28.0"));
            // One package for all: each takes its own platform's library.
            assert!(libraries.insert(r.library.path), "{}", r.library.path);
            assert!(r.library.path.starts_with("runtimes/"));
            assert!(r.notice.contains("Copyright (c) Microsoft Corporation"));
            assert!(
                r.notice
                    .contains("The above copyright notice and this permission notice")
            );
            let mut names = std::collections::HashSet::new();
            for m in r.members() {
                assert!(names.insert(m.name), "{} kept twice", m.name);
                assert!(
                    !m.path.starts_with('/')
                        && !m.path.split('/').any(|p| p == ".." || p.is_empty()),
                    "{}",
                    m.path
                );
                assert!(!m.name.contains('/') && !m.name.contains('\\'));
                assert!(m.bytes > 0);
                assert_eq!(m.sha256.len(), 64);
                assert!(
                    m.sha256
                        .chars()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                );
            }
            assert!(r.kept.iter().any(|m| m.name == "LICENSE"));
            assert!(r.bytes() > r.library.bytes);
            let note = r.license_note();
            assert!(note.contains(r.archive.sha256) && note.contains(r.library.sha256));
            assert!(note.contains("Copyright (c) Microsoft Corporation"));
            assert!(note.contains("does not redistribute"));
        }
        assert_eq!(ONNXRUNTIME_CPU_LINUX_X64.library.name, "libonnxruntime.so");
        assert_eq!(ONNXRUNTIME_CPU_WINDOWS_X64.library.name, "onnxruntime.dll");
        assert_eq!(
            ONNXRUNTIME_CPU_WINDOWS_ARM64.library.name,
            "onnxruntime.dll"
        );
        // Each says what it is for in the note beside it, and the two
        // reasons differ: a processor short of AVX2, or a platform
        // greycard ships nothing for.
        assert!(
            ONNXRUNTIME_CPU_LINUX_X64
                .license_note()
                .contains("to run the models on a processor greycard's own ONNX Runtime cannot run on (one without AVX2).")
        );
        assert!(
            ONNXRUNTIME_CPU_WINDOWS_ARM64
                .license_note()
                .contains("to run the models on Windows on ARM, which greycard ships no ONNX Runtime of its own for.")
        );
        assert!(!ONNXRUNTIME_CPU_WINDOWS_ARM64.purpose.contains("AVX2"));
        // Kept under the name greycard's own library has, on the
        // platform it is offered on; none offered on a Mac, Intel or
        // not, whose package carries its own.
        if let Some(r) = cpu_runtime() {
            assert_eq!(r.library.name, crate::runtime::LIBRARY);
        }
        assert_eq!(
            cpu_runtime().is_some(),
            cfg!(any(
                all(any(target_os = "linux", windows), target_arch = "x86_64"),
                all(windows, target_arch = "aarch64")
            ))
        );
    }

    /// Intel's provider is Intel's wheel from PyPI, keeping the plugin
    /// ONNX Runtime registers and, beside it, what it loads for the NPU
    /// and the notices that go with it; not a runtime the CPU-only
    /// decision could take for its own.
    #[test]
    fn the_npu_provider_is_intels_and_keeps_what_the_plugin_loads() {
        let r = &OPENVINO_NPU_WINDOWS_X64;
        assert!(RUNTIMES.iter().all(|other| other.id != r.id));
        assert!(runtime(r.id).is_none() && model(r.id).is_none());
        assert_eq!(r.publisher, "Intel");
        assert!(
            r.archive
                .url
                .starts_with("https://files.pythonhosted.org/packages/")
        );
        assert!(r.archive.url.ends_with(r.archive.name));
        assert!(r.archive.name.ends_with("-win_amd64.whl"));
        assert!(r.source.contains("onnxruntime-ep-openvino/1.9.0"));
        assert!(r.id.contains("1.9.0") && r.name.contains("1.9.0"));
        let names: Vec<&str> = r.members().map(|m| m.name).collect();
        for wanted in [
            "onnxruntime_providers_openvino_plugin.dll",
            "openvino.dll",
            "openvino_intel_npu_plugin.dll",
            "openvino_onnx_frontend.dll",
            "tbb12.dll",
            "openvino_runtime.manifest",
            "third-party-programs.txt",
        ] {
            assert!(names.contains(&wanted), "{wanted} not kept");
        }
        assert_eq!(names.len(), 7, "{names:?}");
        for m in r.members() {
            assert_eq!(m.path, format!("onnxruntime_ep_openvino/{}", m.name));
            assert!(m.bytes > 0);
            assert_eq!(m.sha256.len(), 64);
        }
        // What is kept is under half of what is fetched.
        assert!(r.bytes() * 2 < r.archive.bytes);
        let note = r.license_note();
        assert!(note.contains("kept as Intel published it"), "{note}");
        assert!(!note.contains("Microsoft"), "{note}");
        assert!(note.contains("third-party-programs.txt"));
        assert!(note.contains(r.archive.sha256) && note.contains(r.library.sha256));
        assert!(note.contains("to run the denoiser on an Intel NPU."));
        assert_eq!(
            openvino_npu().is_some(),
            cfg!(all(windows, target_arch = "x86_64"))
        );
    }
}
