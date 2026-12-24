//! Folds the scale and shift steps of PaddleOCR models into their convolutions.
//!
//! The exported models multiply and add constants after almost every convolution and activation.
//! ONNX Runtime runs each one as its own pass over the whole image, which is about half the work
//! on the processor. `(conv(x) + b) * s + t` is one convolution with other weights, so the result
//! differs only by float rounding. Anything this does not recognize stays as it is.
use oar_ocr::core::ModelSource;
use std::collections::{HashMap, HashSet};

type Fields<'a> = Vec<(u32, Value<'a>)>;

#[derive(Clone)]
enum Value<'a> {
    Number(u64),
    Fixed32([u8; 4]),
    Fixed64([u8; 8]),
    Bytes(std::borrow::Cow<'a, [u8]>),
}

impl Value<'_> {
    fn bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }
}

fn read_number(data: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        number |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(number);
        }
    }
    None
}

fn write_number(output: &mut Vec<u8>, mut number: u64) {
    while number >= 0x80 {
        output.push(number as u8 | 0x80);
        number >>= 7;
    }
    output.push(number as u8);
}

fn parse(mut data: &[u8]) -> Option<Fields<'_>> {
    let mut fields = Vec::new();
    while !data.is_empty() {
        let key = read_number(&mut data)?;
        let value = match key & 7 {
            0 => Value::Number(read_number(&mut data)?),
            1 => {
                let (value, rest) = data.split_first_chunk()?;
                data = rest;
                Value::Fixed64(*value)
            }
            2 => {
                let length = usize::try_from(read_number(&mut data)?).ok()?;
                let (value, rest) = data.split_at_checked(length)?;
                data = rest;
                Value::Bytes(value.into())
            }
            5 => {
                let (value, rest) = data.split_first_chunk()?;
                data = rest;
                Value::Fixed32(*value)
            }
            _ => return None,
        };
        fields.push((u32::try_from(key >> 3).ok()?, value));
    }
    Some(fields)
}

fn write(output: &mut Vec<u8>, field: u32, value: &Value) {
    let key = u64::from(field) << 3;
    match value {
        Value::Number(number) => {
            write_number(output, key);
            write_number(output, *number);
        }
        Value::Fixed64(bytes) => {
            write_number(output, key | 1);
            output.extend_from_slice(bytes);
        }
        Value::Bytes(bytes) => write_bytes(output, field, bytes),
        Value::Fixed32(bytes) => {
            write_number(output, key | 5);
            output.extend_from_slice(bytes);
        }
    }
}

fn write_bytes(output: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    write_number(output, u64::from(field) << 3 | 2);
    write_number(output, bytes.len() as u64);
    output.extend_from_slice(bytes);
}

// Field numbers from the ONNX format, onnx.proto.
const MODEL_GRAPH: u32 = 7;
const GRAPH_NODE: u32 = 1;
const GRAPH_INITIALIZER: u32 = 5;
const GRAPH_OUTPUT: u32 = 12;
const GRAPH_VALUE_INFO: u32 = 13;
const VALUE_NAME: u32 = 1;
const NODE_INPUT: u32 = 1;
const NODE_OUTPUT: u32 = 2;
const NODE_OPERATOR: u32 = 4;
const NODE_ATTRIBUTE: u32 = 5;
const ATTRIBUTE_NAME: u32 = 1;
const ATTRIBUTE_NUMBER: u32 = 3;
const ATTRIBUTE_TENSOR: u32 = 5;
const ATTRIBUTE_GRAPH: u32 = 6;
const ATTRIBUTE_NUMBERS: u32 = 8;
const ATTRIBUTE_GRAPHS: u32 = 11;
const ATTRIBUTE_TYPE: u32 = 20;
const TENSOR_DIMENSIONS: u32 = 1;
const TENSOR_TYPE: u32 = 2;
const TENSOR_FLOATS: u32 = 4;
const TENSOR_NAME: u32 = 8;
const TENSOR_RAW: u32 = 9;
const FLOAT: u64 = 1;

fn text(fields: &Fields, field: u32) -> Option<String> {
    let bytes = fields.iter().find(|(id, _)| *id == field)?.1.bytes()?;
    String::from_utf8(bytes.to_vec()).ok()
}

/// Repeated integers, whether packed or not.
fn numbers(fields: &Fields, field: u32) -> Option<Vec<u64>> {
    let mut result = Vec::new();
    for (_, value) in fields.iter().filter(|(id, _)| *id == field) {
        match value {
            Value::Number(number) => result.push(*number),
            Value::Bytes(bytes) => {
                let mut bytes = bytes.as_ref();
                while !bytes.is_empty() {
                    result.push(read_number(&mut bytes)?);
                }
            }
            _ => return None,
        }
    }
    Some(result)
}

#[derive(Clone)]
struct Tensor {
    shape: Vec<usize>,
    values: Vec<f32>,
}

fn read_tensor(data: &[u8]) -> Option<Tensor> {
    let fields = parse(data)?;
    if numbers(&fields, TENSOR_TYPE)? != [FLOAT] {
        return None;
    }
    let shape: Vec<usize> = numbers(&fields, TENSOR_DIMENSIONS)?
        .into_iter()
        .map(|size| usize::try_from(size).ok())
        .collect::<Option<_>>()?;
    let mut values = Vec::new();
    for (id, value) in &fields {
        match (*id, value) {
            (TENSOR_RAW | TENSOR_FLOATS, Value::Bytes(bytes)) => {
                values.extend(bytes.as_chunks().0.iter().map(|&b| f32::from_le_bytes(b)));
            }
            (TENSOR_FLOATS, Value::Fixed32(bytes)) => values.push(f32::from_le_bytes(*bytes)),
            _ => {}
        }
    }
    (shape.iter().product::<usize>() == values.len()).then_some(Tensor { shape, values })
}

fn write_tensor(name: &str, tensor: &Tensor) -> Vec<u8> {
    let mut output = Vec::with_capacity(tensor.values.len() * 4 + 64);
    for &size in &tensor.shape {
        write(&mut output, TENSOR_DIMENSIONS, &Value::Number(size as u64));
    }
    write(&mut output, TENSOR_TYPE, &Value::Number(FLOAT));
    write_bytes(&mut output, TENSOR_NAME, name.as_bytes());
    let raw: Vec<u8> = tensor.values.iter().flat_map(|v| v.to_le_bytes()).collect();
    write_bytes(&mut output, TENSOR_RAW, &raw);
    output
}

struct Node<'a> {
    operator: String,
    inputs: Vec<String>,
    outputs: Vec<String>,
    /// Everything except the names above.
    rest: Fields<'a>,
}

impl Node<'_> {
    fn attribute(&self, name: &str) -> Option<Vec<u64>> {
        self.rest.iter().find_map(|(id, value)| {
            let fields = (*id == NODE_ATTRIBUTE).then(|| parse(value.bytes()?))??;
            (text(&fields, ATTRIBUTE_NAME)? == name).then(|| {
                let mut found = numbers(&fields, ATTRIBUTE_NUMBER)?;
                found.extend(numbers(&fields, ATTRIBUTE_NUMBERS)?);
                Some(found)
            })?
        })
    }

    fn has_graph(&self) -> bool {
        self.rest.iter().any(|(id, value)| {
            *id == NODE_ATTRIBUTE
                && value.bytes().and_then(parse).is_none_or(|fields| {
                    fields
                        .iter()
                        .any(|(id, _)| matches!(*id, ATTRIBUTE_GRAPH | ATTRIBUTE_GRAPHS))
                })
        })
    }

    fn encode(&self) -> Vec<u8> {
        let mut output = Vec::new();
        for input in &self.inputs {
            write_bytes(&mut output, NODE_INPUT, input.as_bytes());
        }
        for name in &self.outputs {
            write_bytes(&mut output, NODE_OUTPUT, name.as_bytes());
        }
        for (field, value) in &self.rest {
            write(&mut output, *field, value);
        }
        output
    }
}

fn read_node(data: &[u8]) -> Option<Node<'_>> {
    let mut node = Node {
        operator: String::new(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        rest: Vec::new(),
    };
    for (field, value) in parse(data)? {
        let name = || String::from_utf8(value.bytes()?.to_vec()).ok();
        match field {
            NODE_INPUT => node.inputs.push(name()?),
            NODE_OUTPUT => node.outputs.push(name()?),
            _ => {
                if field == NODE_OPERATOR {
                    node.operator = name()?;
                }
                node.rest.push((field, value));
            }
        }
    }
    Some(node)
}

/// A scale and shift with one entry, or one per channel.
struct Affine {
    scale: Vec<f64>,
    shift: Vec<f64>,
}

impl Affine {
    fn identity() -> Self {
        Self {
            scale: vec![1.0],
            shift: vec![0.0],
        }
    }

    /// Entry `channel` of a value that may apply to every channel.
    fn at(values: &[f64], channel: usize) -> f64 {
        values[if values.len() == 1 { 0 } else { channel }]
    }

    fn fits(&self, channels: usize) -> bool {
        [&self.scale, &self.shift]
            .iter()
            .all(|values| values.len() == 1 || values.len() == channels)
    }

    fn then(&mut self, multiply: bool, by: &[f32]) -> Option<()> {
        let combine = |values: &[f64], with: &dyn Fn(f64, f64) -> f64| {
            let length = values.len().max(by.len());
            ((values.len() == 1 || values.len() == length) && (by.len() == 1 || by.len() == length))
                .then(|| {
                    (0..length)
                        .map(|i| {
                            with(
                                Self::at(values, i),
                                f64::from(by[if by.len() == 1 { 0 } else { i }]),
                            )
                        })
                        .collect::<Vec<_>>()
                })
        };
        if multiply {
            self.scale = combine(&self.scale, &|a, b| a * b)?;
            self.shift = combine(&self.shift, &|a, b| a * b)?;
        } else {
            self.shift = combine(&self.shift, &|a, b| a + b)?;
        }
        Some(())
    }
}

struct Graph<'a> {
    nodes: Vec<Option<Node<'a>>>,
    tensors: HashMap<String, Tensor>,
    /// Tensors this made. The others keep their original bytes.
    made: HashSet<String>,
    /// Where each value is read. A graph output counts as a reader that is no node.
    readers: HashMap<String, Vec<Option<usize>>>,
    writers: HashMap<String, usize>,
}

impl<'a> Graph<'a> {
    fn node(&self, index: usize) -> &Node<'a> {
        self.nodes[index].as_ref().expect("a node still in use")
    }

    /// `Mul` or `Add` with a constant: whether it multiplies, the constant, and the other input.
    fn constant_step(&self, index: usize) -> Option<(bool, &Tensor, &String)> {
        let node = self.nodes[index].as_ref()?;
        if !matches!(node.operator.as_str(), "Mul" | "Add") || node.inputs.len() != 2 {
            return None;
        }
        [(0, 1), (1, 0)].into_iter().find_map(|(constant, other)| {
            let tensor = self.tensors.get(&node.inputs[constant])?;
            let shape = tensor.shape.as_slice();
            let usable =
                tensor.values.len() == 1 && shape.len() <= 4 || matches!(shape, [1, _, 1, 1]);
            (usable && !self.tensors.contains_key(&node.inputs[other])).then_some((
                node.operator == "Mul",
                tensor,
                &node.inputs[other],
            ))
        })
    }

    fn only_reader(&self, value: &str) -> Option<usize> {
        match self.readers.get(value)?.as_slice() {
            [Some(reader)] => Some(*reader),
            _ => None,
        }
    }

    /// The weights and offsets of a plain two-dimensional convolution.
    fn convolution(&self, index: usize) -> Option<(&Tensor, Vec<f64>)> {
        let node = self.nodes[index].as_ref()?;
        if node.operator != "Conv" {
            return None;
        }
        let weights = self.tensors.get(node.inputs.get(1)?)?;
        if weights.shape.len() != 4 {
            return None;
        }
        let offsets = match node.inputs.get(2).filter(|name| !name.is_empty()) {
            Some(name) => {
                let offsets = &self.tensors.get(name)?.values;
                offsets.iter().map(|&v| f64::from(v)).collect()
            }
            None => vec![0.0; weights.shape[0]],
        };
        (offsets.len() == weights.shape[0]).then_some((weights, offsets))
    }

    /// Whether `value` is `x * (erf(x / √2) + 1)`. The halving after it completes a GELU, which
    /// ONNX Runtime runs as one step, but only while it finds every part.
    fn is_unhalved_gelu(&self, value: &str) -> bool {
        let written_by = |value: &str, operator: &str| {
            let node = self.nodes[*self.writers.get(value)?].as_ref()?;
            (node.operator == operator).then_some(node)
        };
        written_by(value, "Mul").is_some_and(|product| {
            product.inputs.iter().any(|factor| {
                written_by(factor, "Add")
                    .is_some_and(|sum| sum.inputs.iter().any(|v| written_by(v, "Erf").is_some()))
            })
        })
    }

    fn set_weights(&mut self, index: usize, mut weights: Tensor, mut offsets: Vec<f32>) {
        // Scaling can leave weights too small for a normal float. They add nothing to the
        // result, and processors take many times longer to multiply them.
        for value in weights.values.iter_mut().chain(&mut offsets) {
            if value.is_subnormal() {
                *value = 0.0;
            }
        }
        let output = self.node(index).outputs[0].clone();
        let names = [format!("{output}#weights"), format!("{output}#offsets")];
        let offsets = Tensor {
            shape: vec![offsets.len()],
            values: offsets,
        };
        for (name, tensor) in names.iter().zip([weights, offsets]) {
            self.tensors.insert(name.clone(), tensor);
            self.made.insert(name.clone());
        }
        let node = self.nodes[index].as_mut().expect("the changed convolution");
        node.inputs.truncate(1);
        node.inputs.extend(names);
    }

    fn fold_chain(&mut self, first: usize) -> Option<()> {
        let input = self.constant_step(first)?.2.clone();
        if self.is_unhalved_gelu(&input) {
            return None;
        }
        let mut chain = vec![first];
        while let Some(next) = self.only_reader(&self.node(*chain.last()?).outputs[0]) {
            if self.constant_step(next).is_none() {
                break;
            }
            chain.push(next);
        }
        let mut affine = Affine::identity();
        for &index in &chain {
            let (multiply, tensor, _) = self.constant_step(index)?;
            affine.then(multiply, &tensor.values)?;
        }
        let output = self.node(*chain.last()?).outputs[0].clone();

        // Into the convolution before.
        if let Some(&before) = self.writers.get(&input) {
            if self.only_reader(&input) == Some(first) {
                if let Some((weights, offsets)) = self.convolution(before) {
                    let channels = weights.shape[0];
                    if affine.fits(channels) {
                        let mut weights = weights.clone();
                        let size = weights.values.len() / channels;
                        for (channel, values) in weights.values.chunks_exact_mut(size).enumerate() {
                            let scale = Affine::at(&affine.scale, channel);
                            for value in values {
                                *value = (f64::from(*value) * scale) as f32;
                            }
                        }
                        let offsets = offsets
                            .iter()
                            .enumerate()
                            .map(|(channel, offset)| {
                                (offset * Affine::at(&affine.scale, channel)
                                    + Affine::at(&affine.shift, channel))
                                    as f32
                            })
                            .collect();
                        self.nodes[before].as_mut()?.outputs[0] = output.clone();
                        self.set_weights(before, weights, offsets);
                        self.writers.insert(output, before);
                        self.remove(&chain);
                        return Some(());
                    }
                }
            }
        }

        let after = self.only_reader(&output)?;
        let (weights, offsets) = self.convolution(after)?;
        if self.node(after).inputs[0] != output {
            return None;
        }
        let groups = self.node(after).attribute("group").map_or(1, |g| g[0]) as usize;
        let channels = weights.shape[1] * groups;
        if !affine.fits(channels) {
            return None;
        }
        let padded = self
            .node(after)
            .attribute("pads")
            .is_some_and(|pads| pads.iter().any(|&pad| pad != 0))
            || self.node(after).rest.iter().any(|(id, value)| {
                // Padding chosen at run time.
                *id == NODE_ATTRIBUTE
                    && value
                        .bytes()
                        .and_then(parse)
                        .and_then(|fields| text(&fields, ATTRIBUTE_NAME))
                        .is_none_or(|name| name == "auto_pad")
            });
        if groups == 1 && !padded {
            // Into the convolution after. Padding would bring in zeros that were never shifted.
            let mut weights = weights.clone();
            let per_channel = weights.shape[2] * weights.shape[3];
            let mut folded = Vec::with_capacity(offsets.len());
            let filters = weights.values.chunks_exact_mut(channels * per_channel);
            for (filter, offset) in filters.zip(&offsets) {
                let mut offset = *offset;
                for (channel, values) in filter.chunks_exact_mut(per_channel).enumerate() {
                    let shift = Affine::at(&affine.shift, channel);
                    let scale = Affine::at(&affine.scale, channel);
                    for value in values {
                        offset += f64::from(*value) * shift;
                        *value = (f64::from(*value) * scale) as f32;
                    }
                }
                folded.push(offset as f32);
            }
            self.nodes[after].as_mut()?.inputs[0] = input.clone();
            self.set_weights(after, weights, folded);
            self.read_by(&input, first, after);
            self.remove(&chain);
            return Some(());
        }

        // One convolution per channel, which keeps the memory layout of its neighbours.
        let spread = |values: &[f64]| -> Vec<f32> {
            (0..channels)
                .map(|channel| Affine::at(values, channel) as f32)
                .collect()
        };
        let weights = Tensor {
            shape: vec![channels, 1, 1, 1],
            values: spread(&affine.scale),
        };
        let shift = spread(&affine.shift);
        let last = *chain.last()?;
        let node = self.nodes[last].as_mut()?;
        node.operator = "Conv".into();
        node.inputs = vec![input.clone()];
        node.rest = vec![
            (NODE_OPERATOR, Value::Bytes(b"Conv".as_slice().into())),
            (
                NODE_ATTRIBUTE,
                Value::Bytes(integers("kernel_shape", &[1, 1]).into()),
            ),
            (
                NODE_ATTRIBUTE,
                Value::Bytes(integer("group", channels as u64).into()),
            ),
        ];
        self.set_weights(last, weights, shift);
        self.read_by(&input, first, last);
        self.remove(&chain[..chain.len() - 1]);
        Some(())
    }

    fn read_by(&mut self, value: &str, old: usize, new: usize) {
        for reader in self.readers.get_mut(value).into_iter().flatten() {
            if *reader == Some(old) {
                *reader = Some(new);
            }
        }
    }

    fn remove(&mut self, nodes: &[usize]) {
        for &index in nodes {
            self.nodes[index] = None;
        }
    }
}

fn integer(name: &str, value: u64) -> Vec<u8> {
    let mut output = Vec::new();
    write_bytes(&mut output, ATTRIBUTE_NAME, name.as_bytes());
    write(&mut output, ATTRIBUTE_NUMBER, &Value::Number(value));
    write(&mut output, ATTRIBUTE_TYPE, &Value::Number(2));
    output
}

fn integers(name: &str, values: &[u64]) -> Vec<u8> {
    let mut output = Vec::new();
    write_bytes(&mut output, ATTRIBUTE_NAME, name.as_bytes());
    for &value in values {
        write(&mut output, ATTRIBUTE_NUMBERS, &Value::Number(value));
    }
    write(&mut output, ATTRIBUTE_TYPE, &Value::Number(7));
    output
}

/// The same model with fewer steps, or `None` when there is nothing to change or to understand.
pub fn fold(model: &[u8]) -> Option<Vec<u8>> {
    let model = parse(model)?;
    let mut graphs = model.iter().filter(|(id, _)| *id == MODEL_GRAPH);
    let fields = parse(graphs.next()?.1.bytes()?)?;
    if graphs.next().is_some() {
        return None;
    }

    let mut outputs = HashSet::new();
    let mut tensors = HashMap::new();
    let mut nodes = Vec::new();
    let mut renamed = HashMap::<String, String>::new();
    for (field, value) in &fields {
        if *field == GRAPH_OUTPUT {
            outputs.insert(text(&parse(value.bytes()?)?, VALUE_NAME)?);
        }
    }
    let mut wanted = HashSet::new();
    for (field, value) in &fields {
        if *field == GRAPH_NODE {
            let mut node = read_node(value.bytes()?)?;
            if node.has_graph() {
                return None;
            }
            for input in &mut node.inputs {
                if let Some(name) = renamed.get(input) {
                    input.clone_from(name);
                }
            }
            if node.operator == "Identity" && !outputs.contains(node.outputs.first()?) {
                renamed.insert(node.outputs[0].clone(), node.inputs.first()?.clone());
                continue;
            }
            if node.operator == "Constant" {
                let tensor = node.rest.iter().find_map(|(id, value)| {
                    let fields = (*id == NODE_ATTRIBUTE).then(|| parse(value.bytes()?))??;
                    let tensor = fields.iter().find(|(id, _)| *id == ATTRIBUTE_TENSOR)?;
                    read_tensor(tensor.1.bytes()?)
                });
                if let Some(tensor) = tensor {
                    tensors.insert(node.outputs.first()?.clone(), tensor);
                }
            }
            if matches!(node.operator.as_str(), "Conv" | "Mul" | "Add") {
                wanted.extend(node.inputs.iter().cloned());
            }
            nodes.push(Some(node));
        }
    }
    // The other weights stay as they are, and in some models they are most of the file.
    for (_, value) in fields.iter().filter(|(id, _)| *id == GRAPH_INITIALIZER) {
        let bytes = value.bytes()?;
        let name = text(&parse(bytes)?, TENSOR_NAME)?;
        if wanted.contains(&name) {
            if let Some(tensor) = read_tensor(bytes) {
                tensors.insert(name, tensor);
            }
        }
    }

    let mut readers = HashMap::<String, Vec<Option<usize>>>::new();
    let mut writers = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        let node = node.as_ref()?;
        for input in &node.inputs {
            readers.entry(input.clone()).or_default().push(Some(index));
        }
        for output in &node.outputs {
            writers.insert(output.clone(), index);
        }
    }
    for output in outputs {
        readers.entry(output).or_default().push(None);
    }
    let mut graph = Graph {
        nodes,
        tensors,
        made: HashSet::new(),
        readers,
        writers,
    };
    for index in 0..graph.nodes.len() {
        graph.fold_chain(index);
    }
    if graph.made.is_empty() {
        return None;
    }

    let used: HashSet<&String> = graph
        .nodes
        .iter()
        .flatten()
        .flat_map(|n| &n.inputs)
        .collect();
    let written: HashSet<&String> = graph
        .nodes
        .iter()
        .flatten()
        .flat_map(|n| &n.outputs)
        .collect();
    let mut body = Vec::new();
    for node in graph.nodes.iter().flatten() {
        write_bytes(&mut body, GRAPH_NODE, &node.encode());
    }
    let mut made: Vec<_> = graph
        .made
        .iter()
        .filter(|name| used.contains(name))
        .collect();
    made.sort();
    for name in made {
        write_bytes(
            &mut body,
            GRAPH_INITIALIZER,
            &write_tensor(name, &graph.tensors[name]),
        );
    }
    for (field, value) in &fields {
        match *field {
            GRAPH_NODE => {}
            GRAPH_VALUE_INFO => {
                // The values left have the shapes they had. ONNX Runtime needs those to join
                // the steps of attention and other blocks.
                let bytes = value.bytes()?;
                if written.contains(&text(&parse(bytes)?, VALUE_NAME)?) {
                    write_bytes(&mut body, GRAPH_VALUE_INFO, bytes);
                }
            }
            GRAPH_INITIALIZER => {
                let bytes = value.bytes()?;
                if used.contains(&text(&parse(bytes)?, TENSOR_NAME)?) {
                    write_bytes(&mut body, GRAPH_INITIALIZER, bytes);
                }
            }
            _ => write(&mut body, *field, value),
        }
    }
    let mut output = Vec::with_capacity(body.len() + 1024);
    for (field, value) in &model {
        if *field == MODEL_GRAPH {
            write_bytes(&mut output, MODEL_GRAPH, &body);
        } else {
            write(&mut output, *field, value);
        }
    }
    Some(output)
}

/// The model at `path`. With `folded`, it has fewer steps when that is possible.
pub fn load(path: &std::path::Path, folded: bool) -> std::io::Result<ModelSource> {
    if folded {
        if let Some(model) = fold(&std::fs::read(path)?) {
            return Ok(model.into());
        }
    }
    Ok(path.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(operator: &str, inputs: &[&str], output: &str, attributes: &[Vec<u8>]) -> Vec<u8> {
        let mut rest = vec![(
            NODE_OPERATOR,
            Value::Bytes(operator.as_bytes().to_vec().into()),
        )];
        rest.extend(
            attributes
                .iter()
                .map(|a| (NODE_ATTRIBUTE, Value::Bytes(a.clone().into()))),
        );
        Node {
            operator: operator.into(),
            inputs: inputs.iter().map(|&name| name.into()).collect(),
            outputs: vec![output.into()],
            rest,
        }
        .encode()
    }

    fn model(nodes: &[Vec<u8>], tensors: &[(&str, &[usize], &[f32])]) -> Vec<u8> {
        let mut graph = Vec::new();
        for node in nodes {
            write_bytes(&mut graph, GRAPH_NODE, node);
        }
        for (name, shape, values) in tensors {
            let tensor = Tensor {
                shape: shape.to_vec(),
                values: values.to_vec(),
            };
            write_bytes(&mut graph, GRAPH_INITIALIZER, &write_tensor(name, &tensor));
        }
        let mut output = Vec::new();
        write_bytes(&mut output, VALUE_NAME, b"out");
        write_bytes(&mut graph, GRAPH_OUTPUT, &output);
        let mut model = Vec::new();
        write_bytes(&mut model, MODEL_GRAPH, &graph);
        model
    }

    /// The operators and the constants each reads, in order.
    fn steps(model: &[u8]) -> Vec<(String, Vec<Vec<f32>>)> {
        let model = parse(model).unwrap();
        let graph = parse(model[0].1.bytes().unwrap()).unwrap();
        let tensors: HashMap<_, _> = graph
            .iter()
            .filter(|(id, _)| *id == GRAPH_INITIALIZER)
            .map(|(_, value)| {
                let bytes = value.bytes().unwrap();
                let name = text(&parse(bytes).unwrap(), TENSOR_NAME).unwrap();
                (name, read_tensor(bytes).unwrap().values)
            })
            .collect();
        graph
            .iter()
            .filter(|(id, _)| *id == GRAPH_NODE)
            .map(|(_, value)| {
                let node = read_node(value.bytes().unwrap()).unwrap();
                let constants = node.inputs.iter().filter_map(|name| tensors.get(name));
                (node.operator, constants.cloned().collect())
            })
            .collect()
    }

    #[test]
    fn steps_after_and_before_a_convolution_become_part_of_it() {
        let model = model(
            &[
                node("Conv", &["x", "w"], "a", &[]),
                node("Add", &["a", "b"], "c", &[]),
                node("Identity", &["c"], "d", &[]),
                node("Mul", &["s", "d"], "e", &[]),
                node("Relu", &["e"], "f", &[]),
                node("Mul", &["f", "s"], "g", &[]),
                node("Add", &["g", "s"], "h", &[]),
                node("Conv", &["h", "v"], "out", &[]),
            ],
            &[
                ("w", &[2, 1, 1, 1], &[3.0, 4.0]),
                ("b", &[1, 2, 1, 1], &[1.0, -1.0]),
                ("s", &[1], &[2.0]),
                ("v", &[1, 2, 1, 1], &[5.0, 7.0]),
            ],
        );
        let folded = steps(&fold(&model).unwrap());
        let expected = [
            ("Conv", vec![vec![6.0, 8.0], vec![2.0, -2.0]]),
            ("Relu", vec![]),
            ("Conv", vec![vec![10.0, 14.0], vec![24.0]]),
        ];
        assert_eq!(folded, expected.map(|(name, c)| (name.to_owned(), c)));
    }

    #[test]
    fn known_shapes_stay_with_the_values_that_are_left() {
        let mut graph = Vec::new();
        for (operator, inputs, output) in [("Conv", ["x", "w"], "a"), ("Mul", ["a", "w"], "out")] {
            write_bytes(
                &mut graph,
                GRAPH_NODE,
                &node(operator, &inputs, output, &[]),
            );
        }
        let tensor = Tensor {
            shape: vec![1, 1, 1, 1],
            values: vec![2.0],
        };
        write_bytes(&mut graph, GRAPH_INITIALIZER, &write_tensor("w", &tensor));
        for name in ["a", "out"] {
            let mut info = Vec::new();
            write_bytes(&mut info, VALUE_NAME, name.as_bytes());
            write_bytes(&mut graph, GRAPH_VALUE_INFO, &info);
        }
        let mut model = Vec::new();
        write_bytes(&mut model, MODEL_GRAPH, &graph);
        let folded = fold(&model).unwrap();
        let model = parse(&folded).unwrap();
        let known: Vec<_> = parse(model[0].1.bytes().unwrap())
            .unwrap()
            .iter()
            .filter(|(id, _)| *id == GRAPH_VALUE_INFO)
            .map(|(_, value)| text(&parse(value.bytes().unwrap()).unwrap(), VALUE_NAME).unwrap())
            .collect();
        assert_eq!(known, ["out"]);
    }

    #[test]
    fn a_padded_convolution_gets_its_own_scale_and_shift_step() {
        let pads = integers("pads", &[1, 1, 1, 1]);
        let model = model(
            &[
                node("Add", &["x", "s"], "a", &[]),
                node("Conv", &["a", "v"], "out", &[pads, integer("group", 2)]),
            ],
            &[("s", &[1], &[2.0]), ("v", &[2, 1, 1, 1], &[5.0, 7.0])],
        );
        let folded = steps(&fold(&model).unwrap());
        assert_eq!(folded.len(), 2);
        assert_eq!(
            folded[0],
            ("Conv".to_owned(), vec![vec![1.0, 1.0], vec![2.0, 2.0]])
        );
        assert_eq!(folded[1].1, [vec![5.0, 7.0]]);
    }

    #[test]
    fn a_gelu_stays_whole_and_weights_never_become_subnormal() {
        let model = model(
            &[
                node("Div", &["x", "r"], "a", &[]),
                node("Erf", &["a"], "b", &[]),
                node("Add", &["b", "one"], "c", &[]),
                node("Mul", &["x", "c"], "d", &[]),
                node("Mul", &["d", "half"], "e", &[]),
                node("Conv", &["e", "w"], "f", &[]),
                node("Mul", &["f", "tiny"], "out", &[]),
            ],
            &[
                ("r", &[1], &[1.5]),
                ("one", &[1], &[1.0]),
                ("half", &[1], &[0.5]),
                ("tiny", &[1], &[1e-20]),
                ("w", &[1, 2, 1, 1], &[1.0, 1e-20]),
            ],
        );
        let folded = steps(&fold(&model).unwrap());
        let operators: Vec<_> = folded.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(operators, ["Div", "Erf", "Add", "Mul", "Mul", "Conv"]);
        assert_eq!(folded[4].1, [vec![0.5]]);
        assert_eq!(folded[5].1, [vec![1e-20, 0.0], vec![0.0]]);
    }

    #[test]
    fn values_with_other_readers_and_unknown_data_stay_unchanged() {
        let shared = model(
            &[
                node("Conv", &["x", "w"], "a", &[]),
                node("Mul", &["a", "s"], "b", &[]),
                node("Concat", &["a", "b"], "out", &[]),
            ],
            &[("w", &[1, 1, 1, 1], &[3.0]), ("s", &[1], &[2.0])],
        );
        assert!(fold(&shared).is_none());
        assert!(fold(b"not a model").is_none());
        assert!(fold(&[]).is_none());
        assert!(fold(&shared[..shared.len() - 3]).is_none());
    }
}
