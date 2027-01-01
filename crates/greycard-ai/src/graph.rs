//! The denoisers' graph made over for ONNX Runtime's WebGPU provider,
//! as the file is opened: the same arithmetic on the same weights, in an
//! order and a shape that provider runs quicker
//! (`docs/notes/1169-the-denoisers-graph-on-webgpu.md` has the
//! measurements). The file in the store is not touched, and the other
//! providers open it as it is.
//!
//! What costs time there is not only the arithmetic. The provider keeps
//! the buffers it lets go of for the next run, but not the largest, and
//! the last layers work on 96 planes at full resolution, some 550 MB
//! each: every one of those a run makes is allocated and cleared by the
//! driver again, 10 to 15 ms each on a Radeon RX 9070 XT, beside 160 ms
//! of arithmetic. So the fewer of them the better. Three changes, all at
//! the network's end, which every tier shares:
//!
//! - the leaky ReLU after the head's pixel shuffle goes before it. It
//!   works on each value alone, so the order is nothing to the answer,
//!   and before the shuffle it is fused into the head's convolution;
//! - the mosaic and what sits beside it are joined first and passed
//!   through a convolution that copies them, then joined to the
//!   features. The provider works in NHWC and the file in NCHW; with an
//!   input of the join coming from a convolution, ONNX Runtime joins in
//!   NHWC, where it turned 96 planes to NCHW and back for it;
//! - the last convolution makes four planes, the fourth zeros, and three
//!   are kept: the provider has a shader for multiples of four, and
//!   takes twice as long to make three without it.
//!
//! A graph that does not end as the denoisers' do is left alone, and so
//! is a Bayer one on a card where this was not measured to be quicker
//! ([`for_webgpu`]).

use std::path::Path;

use crate::denoise::Takes;

/// The largest file read to see whether it is a denoiser: the shipped
/// ones are under 10 MB, and the other models run to gigabytes.
const LARGEST: u64 = 32 << 20;

/// A field of a protobuf message, by its wire type.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Int(u64),
    Fixed64([u8; 8]),
    Bytes(Vec<u8>),
    Fixed32([u8; 4]),
}

/// A protobuf message as its fields, numbered, in the order they came:
/// all of ONNX that is needed here, with whatever is not known kept.
#[derive(Clone, Debug, Default, PartialEq)]
struct Message(Vec<(u32, Value)>);

/// The fields read, by ONNX's own names (`onnx.proto`).
mod field {
    pub const MODEL_GRAPH: u32 = 7;
    pub const GRAPH_NODE: u32 = 1;
    pub const GRAPH_INITIALIZER: u32 = 5;
    pub const GRAPH_INPUT: u32 = 11;
    pub const GRAPH_OUTPUT: u32 = 12;
    pub const NODE_INPUT: u32 = 1;
    pub const NODE_OUTPUT: u32 = 2;
    pub const NODE_NAME: u32 = 3;
    pub const NODE_OP: u32 = 4;
    pub const NODE_ATTRIBUTE: u32 = 5;
    pub const ATTRIBUTE_NAME: u32 = 1;
    pub const ATTRIBUTE_INT: u32 = 3;
    pub const ATTRIBUTE_INTS: u32 = 8;
    pub const ATTRIBUTE_TYPE: u32 = 20;
    pub const TENSOR_DIMS: u32 = 1;
    pub const TENSOR_TYPE: u32 = 2;
    pub const TENSOR_NAME: u32 = 8;
    pub const TENSOR_RAW: u32 = 9;
    pub const VALUE_NAME: u32 = 1;
}

/// ONNX's numbers for a tensor's type and an attribute's.
const FLOAT: u64 = 1;
const INT64: u64 = 7;
const ATTRIBUTE_IS_INT: u64 = 2;
const ATTRIBUTE_IS_INTS: u64 = 7;

fn read_varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

impl Message {
    fn parse(mut bytes: &[u8]) -> Option<Self> {
        let mut fields = Vec::new();
        while !bytes.is_empty() {
            let key = read_varint(&mut bytes)?;
            let value = match key & 7 {
                0 => Value::Int(read_varint(&mut bytes)?),
                1 => {
                    let (v, rest) = bytes.split_first_chunk()?;
                    bytes = rest;
                    Value::Fixed64(*v)
                }
                2 => {
                    let n = usize::try_from(read_varint(&mut bytes)?).ok()?;
                    let (v, rest) = bytes.split_at_checked(n)?;
                    bytes = rest;
                    Value::Bytes(v.to_vec())
                }
                5 => {
                    let (v, rest) = bytes.split_first_chunk()?;
                    bytes = rest;
                    Value::Fixed32(*v)
                }
                _ => return None,
            };
            fields.push((u32::try_from(key >> 3).ok()?, value));
        }
        Some(Self(fields))
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (number, value) in &self.0 {
            let key = u64::from(*number) << 3;
            match value {
                Value::Int(v) => {
                    write_varint(&mut out, key);
                    write_varint(&mut out, *v);
                }
                Value::Fixed64(v) => {
                    write_varint(&mut out, key | 1);
                    out.extend(v);
                }
                Value::Bytes(v) => {
                    write_varint(&mut out, key | 2);
                    write_varint(&mut out, v.len() as u64);
                    out.extend(v);
                }
                Value::Fixed32(v) => {
                    write_varint(&mut out, key | 5);
                    out.extend(v);
                }
            }
        }
        out
    }

    fn with(mut self, number: u32, bytes: impl Into<Vec<u8>>) -> Self {
        self.0.push((number, Value::Bytes(bytes.into())));
        self
    }

    fn with_int(mut self, number: u32, value: u64) -> Self {
        self.0.push((number, Value::Int(value)));
        self
    }

    fn all(&self, number: u32) -> impl Iterator<Item = &[u8]> {
        self.0.iter().filter_map(move |(n, v)| match v {
            Value::Bytes(b) if *n == number => Some(b.as_slice()),
            _ => None,
        })
    }

    fn messages(&self, number: u32) -> Option<Vec<Self>> {
        self.all(number).map(Self::parse).collect()
    }

    /// The first of a text field, empty where there is none, which is
    /// what protobuf means by leaving it out.
    fn text(&self, number: u32) -> &str {
        self.texts(number).first().copied().unwrap_or_default()
    }

    fn texts(&self, number: u32) -> Vec<&str> {
        self.all(number)
            .map(|b| std::str::from_utf8(b).unwrap_or_default())
            .collect()
    }

    fn int(&self, number: u32) -> Option<u64> {
        self.0.iter().find_map(|(n, v)| match v {
            Value::Int(i) if *n == number => Some(*i),
            _ => None,
        })
    }

    /// A repeated number, packed or not.
    fn ints(&self, number: u32) -> Option<Vec<u64>> {
        let mut out = Vec::new();
        for (_, value) in self.0.iter().filter(|(n, _)| *n == number) {
            match value {
                Value::Int(v) => out.push(*v),
                Value::Bytes(b) => {
                    let mut b = b.as_slice();
                    while !b.is_empty() {
                        out.push(read_varint(&mut b)?);
                    }
                }
                _ => return None,
            }
        }
        Some(out)
    }

    /// Every field `number` taken out and `messages` put at the end.
    fn replace(&mut self, number: u32, messages: &[Self]) {
        self.0.retain(|(n, _)| *n != number);
        self.0.extend(
            messages
                .iter()
                .map(|m| (number, Value::Bytes(m.to_bytes()))),
        );
    }

    /// A node's inputs and outputs, named again.
    fn rewire(&mut self, inputs: &[&str], outputs: &[&str]) {
        self.0
            .retain(|(n, _)| ![field::NODE_INPUT, field::NODE_OUTPUT].contains(n));
        for (number, names) in [(field::NODE_INPUT, inputs), (field::NODE_OUTPUT, outputs)] {
            self.0
                .extend(names.iter().map(|n| (number, Value::Bytes((*n).into()))));
        }
    }
}

fn node(op: &str, name: &str, inputs: &[&str], output: &str) -> Message {
    let mut m = Message::default()
        .with(field::NODE_NAME, name)
        .with(field::NODE_OP, op);
    m.rewire(inputs, &[output]);
    m
}

fn int_attribute(name: &str, value: u64) -> Vec<u8> {
    Message::default()
        .with(field::ATTRIBUTE_NAME, name)
        .with_int(field::ATTRIBUTE_INT, value)
        .with_int(field::ATTRIBUTE_TYPE, ATTRIBUTE_IS_INT)
        .to_bytes()
}

fn ints_attribute(name: &str, values: &[u64]) -> Vec<u8> {
    values
        .iter()
        .fold(
            Message::default().with(field::ATTRIBUTE_NAME, name),
            |m, &v| m.with_int(field::ATTRIBUTE_INTS, v),
        )
        .with_int(field::ATTRIBUTE_TYPE, ATTRIBUTE_IS_INTS)
        .to_bytes()
}

fn tensor(name: &str, dims: &[u64], kind: u64, raw: Vec<u8>) -> Message {
    dims.iter()
        .fold(Message::default(), |m, &d| {
            m.with_int(field::TENSOR_DIMS, d)
        })
        .with_int(field::TENSOR_TYPE, kind)
        .with(field::TENSOR_NAME, name)
        .with(field::TENSOR_RAW, raw)
}

/// The denoiser at `path` made over for WebGPU, or `None` where the file
/// is not one, or is one for Bayer and `bayer` says the card runs those
/// quicker as they are, to be opened as it is.
pub(crate) fn for_webgpu(path: &Path, bayer: impl FnOnce() -> bool) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > LARGEST {
        return None;
    }
    let model = std::fs::read(path).ok()?;
    let made_over = rewritten(&model)?;
    (!takes_bayer(&model) || bayer()).then_some(made_over)
}

/// Whether `model` takes a Bayer mosaic, told by its input's name.
fn takes_bayer(model: &[u8]) -> bool {
    let inputs = || {
        let model = Message::parse(model)?;
        Message::parse(model.all(field::MODEL_GRAPH).next()?)?.messages(field::GRAPH_INPUT)
    };
    inputs().is_some_and(|i| {
        i.iter()
            .any(|i| i.text(field::VALUE_NAME) == Takes::Bayer.input())
    })
}

/// `model`, an ONNX file's bytes, with the three changes made, or `None`
/// where it does not end as the denoisers' graphs do.
fn rewritten(model: &[u8]) -> Option<Vec<u8>> {
    let mut model = Message::parse(model)?;
    let mut graph = Message::parse(model.all(field::MODEL_GRAPH).next()?)?;
    let mut nodes = graph.messages(field::GRAPH_NODE)?;
    let mut tensors = graph.messages(field::GRAPH_INITIALIZER)?;

    // The end, and only the end: these seven nodes, each fed by the one
    // before it alone.
    let at = nodes
        .iter()
        .position(|n| n.text(field::NODE_NAME) == "/head/Conv")?;
    let find = |op: &str, from: &str| -> Option<usize> {
        let mut readers = nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.texts(field::NODE_INPUT).contains(&from));
        let (i, n) = readers.next()?;
        let alone = readers.next().is_none();
        let first = n.texts(field::NODE_INPUT).first() == Some(&from);
        (alone && first && n.text(field::NODE_OP) == op).then_some(i)
    };
    let out = |i: usize| nodes[i].text(field::NODE_OUTPUT);
    let shuffle = find("DepthToSpace", out(at))?;
    let relu = find("LeakyRelu", out(shuffle))?;
    let join = find("Concat", out(relu))?;
    let post = find("Conv", out(join))?;
    let post_relu = find("LeakyRelu", out(post))?;
    let last = find("Conv", out(post_relu))?;
    let outputs = graph.messages(field::GRAPH_OUTPUT)?;
    let [output] = outputs.as_slice() else {
        return None;
    };
    let output = output.text(field::VALUE_NAME).to_string();
    if out(last) != output || shuffle >= relu {
        return None;
    }

    let owned = |i: usize, number: u32| -> Vec<String> {
        nodes[i]
            .texts(number)
            .into_iter()
            .map(String::from)
            .collect()
    };
    let shape = |name: &str| -> Option<Vec<u64>> {
        tensors
            .iter()
            .find(|t| t.text(field::TENSOR_NAME) == name)?
            .ints(field::TENSOR_DIMS)
    };
    // The planes joined to the features: what the convolution after the
    // join takes, less what the shuffle by two leaves of the head's.
    let weight = |i: usize| owned(i, field::NODE_INPUT).get(1).cloned();
    let features = shape(&weight(at)?)?.first()? / 4;
    let beside = shape(&weight(post)?)?.get(1)?.checked_sub(features)?;
    let joined = owned(join, field::NODE_INPUT);
    if beside == 0 || joined.len() < 2 {
        return None;
    }

    // The last convolution's weights and bias, read by it alone, with a
    // fourth plane of zeros.
    let last_inputs = owned(last, field::NODE_INPUT);
    let [_, last_weight, last_bias] = last_inputs.as_slice() else {
        return None;
    };
    for name in [last_weight, last_bias] {
        let readers = nodes
            .iter()
            .filter(|n| n.texts(field::NODE_INPUT).contains(&name.as_str()));
        if readers.count() != 1 {
            return None;
        }
        let t = tensors
            .iter_mut()
            .find(|t| t.text(field::TENSOR_NAME) == name)?;
        let mut dims = t.ints(field::TENSOR_DIMS)?;
        let mut raw = t.all(field::TENSOR_RAW).next()?.to_vec();
        let values = dims.iter().product::<u64>();
        if dims.first() != Some(&3)
            || t.int(field::TENSOR_TYPE) != Some(FLOAT)
            || raw.len() as u64 != 4 * values
        {
            return None;
        }
        raw.resize(raw.len() / 3 * 4, 0);
        dims[0] = 4;
        *t = tensor(name, &dims, FLOAT, raw);
    }

    let shuffle_in = owned(shuffle, field::NODE_INPUT).remove(0);
    let relu_out = owned(relu, field::NODE_OUTPUT).remove(0);
    let join_out = owned(join, field::NODE_OUTPUT).remove(0);
    let names: Vec<&str> = joined.iter().map(String::as_str).collect();
    let last_names: Vec<&str> = last_inputs.iter().map(String::as_str).collect();

    nodes[relu].rewire(&[&shuffle_in], &["greycard_relu"]);
    nodes[shuffle].rewire(&["greycard_relu"], &[&relu_out]);
    nodes[last].rewire(&last_names, &["greycard_four"]);
    let slice = node(
        "Slice",
        "greycard_three",
        &[
            "greycard_four",
            "greycard_from",
            "greycard_to",
            "greycard_axis",
        ],
        &output,
    );
    let axis = || int_attribute("axis", 1);
    let join_beside = node("Concat", "greycard_beside", &names[1..], "greycard_beside")
        .with(field::NODE_ATTRIBUTE, axis());
    let copy = node(
        "Conv",
        "greycard_copy",
        &["greycard_beside", "greycard_identity"],
        "greycard_copy",
    )
    .with(
        field::NODE_ATTRIBUTE,
        ints_attribute("kernel_shape", &[1, 1]),
    );
    let join_all = node(
        "Concat",
        "greycard_join",
        &[names[0], "greycard_copy"],
        &join_out,
    )
    .with(field::NODE_ATTRIBUTE, axis());

    // A graph's nodes are listed each after what it reads.
    nodes.swap(shuffle, relu);
    nodes.insert(last + 1, slice);
    nodes.splice(join..=join, [join_beside, copy, join_all]);

    let identity = (0..beside * beside)
        .map(|i| f32::from(u8::from(i % (beside + 1) == 0)))
        .flat_map(f32::to_le_bytes)
        .collect();
    tensors.push(tensor(
        "greycard_identity",
        &[beside, beside, 1, 1],
        FLOAT,
        identity,
    ));
    for (name, value) in [
        ("greycard_from", 0i64),
        ("greycard_to", 3),
        ("greycard_axis", 1),
    ] {
        tensors.push(tensor(name, &[1], INT64, value.to_le_bytes().to_vec()));
    }

    graph.replace(field::GRAPH_NODE, &nodes);
    graph.replace(field::GRAPH_INITIALIZER, &tensors);
    model.replace(field::MODEL_GRAPH, &[graph]);
    Some(model.to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ort::session::Session;
    use ort::value::Tensor;

    const HEAD: u64 = 8;
    const POST: u64 = 5;

    fn conv(name: &str, input: &str, weight: &str, output: &str) -> Message {
        let bias = format!("{weight}.bias");
        node("Conv", name, &[input, weight, &bias], output)
            .with(
                field::NODE_ATTRIBUTE,
                ints_attribute("kernel_shape", &[3, 3]),
            )
            .with(field::NODE_ATTRIBUTE, ints_attribute("pads", &[1; 4]))
    }

    /// A small network that ends as the denoisers do: four packed planes
    /// in, a head of eight, and the mosaic put beside the features twice.
    fn small() -> Vec<u8> {
        let mut seed = 7u32;
        let mut weights = |name: &str, dims: &[u64]| {
            let raw = (0..dims.iter().product())
                .flat_map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed as f32 / u32::MAX as f32 - 0.5).to_le_bytes()
                })
                .collect();
            tensor(name, dims, FLOAT, raw)
        };
        let shuffle = |name: &str, from: &str, to: &str| {
            node("DepthToSpace", name, &[from], to)
                .with(field::NODE_ATTRIBUTE, int_attribute("blocksize", 2))
        };
        let nodes = [
            shuffle("mosaic", "packed", "mosaic"),
            conv("/head/Conv", "packed", "head", "h"),
            shuffle("shuffle", "h", "s"),
            node("LeakyRelu", "relu", &["s"], "f"),
            node("Concat", "join", &["f", "mosaic", "mosaic"], "j")
                .with(field::NODE_ATTRIBUTE, int_attribute("axis", 1)),
            conv("post", "j", "post", "p"),
            node("LeakyRelu", "post relu", &["p"], "q"),
            conv("last", "q", "last", "rgb"),
        ];
        let tensors = [
            weights("head", &[HEAD, 4, 3, 3]),
            weights("head.bias", &[HEAD]),
            weights("post", &[POST, HEAD / 4 + 2, 3, 3]),
            weights("post.bias", &[POST]),
            weights("last", &[3, POST, 3, 3]),
            weights("last.bias", &[3]),
        ];
        // A float tensor of free height and width.
        let value = |name: &str, planes: u64| {
            let dim = |m: Message| m.to_bytes();
            let shape = Message::default()
                .with(1, dim(Message::default().with_int(1, 1)))
                .with(1, dim(Message::default().with_int(1, planes)))
                .with(1, dim(Message::default().with(2, "h")))
                .with(1, dim(Message::default().with(2, "w")));
            let kind = Message::default()
                .with_int(1, FLOAT)
                .with(2, shape.to_bytes());
            Message::default()
                .with(field::VALUE_NAME, name)
                .with(2, Message::default().with(1, kind.to_bytes()).to_bytes())
        };
        let mut graph = Message::default().with(2, "small");
        graph.replace(field::GRAPH_NODE, &nodes);
        graph.replace(field::GRAPH_INITIALIZER, &tensors);
        graph.replace(field::GRAPH_INPUT, &[value("packed", 4)]);
        graph.replace(field::GRAPH_OUTPUT, &[value("rgb", 3)]);
        Message::default()
            .with_int(1, 8)
            .with(field::MODEL_GRAPH, graph.to_bytes())
            .with(8, Message::default().with_int(2, 17).to_bytes())
            .to_bytes()
    }

    fn run(model: &[u8]) -> Vec<f32> {
        let mut session = Session::builder()
            .unwrap()
            .commit_from_memory(model)
            .unwrap();
        let (h, w) = (12, 10);
        let input: Vec<f32> = (0..4 * h * w).map(|i| (i as f32 * 0.7).sin()).collect();
        let input = Tensor::from_array(([1, 4, h, w], input)).unwrap();
        let out = session.run(ort::inputs!["packed" => input]).unwrap();
        let (shape, rgb) = out["rgb"].try_extract_tensor::<f32>().unwrap();
        assert_eq!(&shape[..], [1, 3, 24, 20]);
        rgb.to_vec()
    }

    #[test]
    fn a_message_is_written_as_it_was_read() {
        for file in ["replicate.onnx", "replicate-xtrans.onnx"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(file);
            let bytes = std::fs::read(path).unwrap();
            assert_eq!(Message::parse(&bytes).unwrap().to_bytes(), bytes, "{file}");
            assert_eq!(rewritten(&bytes), None, "{file} does not end as they do");
        }
        assert_eq!(Message::parse(&[0x0a, 5, 1]), None, "cut short");
        assert_eq!(rewritten(b"not a model"), None);
    }

    /// The graph made over answers as the graph it was made from.
    #[test]
    fn the_answer_is_the_same() {
        let model = small();
        let made_over = rewritten(&model).expect("it ends as the denoisers do");
        assert_eq!(rewritten(&made_over), None, "made over once");
        if let Err(why) = crate::runtime::status() {
            crate::runtime::absent_in_test(why);
            return;
        }
        crate::runtime::init().unwrap();
        let (before, after) = (run(&model), run(&made_over));
        let most = before
            .iter()
            .zip(&after)
            .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(before.iter().any(|v| v.abs() > 0.1));
        assert!(most < 1e-5, "{most}");
    }

    /// A Bayer denoiser is made over only where the card is one for it,
    /// an X-Trans one wherever it is opened.
    #[test]
    fn a_bayer_graph_is_made_over_where_the_card_is_one_for_it() {
        let dir = greycard_core::testing::Scratch::new("graph-for-webgpu");
        let path = dir.join("denoiser.onnx");
        let bayer = small();
        std::fs::write(&path, &bayer).unwrap();
        assert!(for_webgpu(&path, || true).is_some());
        assert_eq!(for_webgpu(&path, || false), None);

        let mut model = Message::parse(&bayer).unwrap();
        let mut graph = Message::parse(model.all(field::MODEL_GRAPH).next().unwrap()).unwrap();
        let mosaic = Message::default().with(field::VALUE_NAME, "mosaic");
        graph.replace(field::GRAPH_INPUT, &[mosaic]);
        model.replace(field::MODEL_GRAPH, &[graph]);
        std::fs::write(&path, model.to_bytes()).unwrap();
        assert!(for_webgpu(&path, || false).is_some());
    }

    /// A value of the end read elsewhere too is not taken out of it.
    #[test]
    fn a_graph_that_reads_its_end_elsewhere_is_left_alone() {
        let mut model = Message::parse(&small()).unwrap();
        let mut graph = Message::parse(model.all(field::MODEL_GRAPH).next().unwrap()).unwrap();
        let mut nodes = graph.messages(field::GRAPH_NODE).unwrap();
        nodes.push(node("Relu", "aside", &["s"], "aside"));
        graph.replace(field::GRAPH_NODE, &nodes);
        model.replace(field::MODEL_GRAPH, &[graph]);
        assert_eq!(rewritten(&model.to_bytes()), None);
    }
}
