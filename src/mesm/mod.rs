//! Labels a mesm-tts voice as a Kokoro voice, so that sherpa-onnx speaks with it. The network
//! stays as its makers published it. Sherpa expects another name, one more input, a flat output and
//! a few facts about the voice, and writes some sounds differently. See [`sounds`].
mod sounds;

use anyhow::{Context, Result};
use std::ops::Range;
use std::path::Path;

/// The signs for sounds that both know, one per line.
const TOKENS: &str = include_str!("../../assets/catalog/kokoro-tokens.txt");
/// Kokoro mixes its voices from this table. These voices have no use for it.
const STYLES: usize = 510 * 256 * 4;

// Numbers of the fields in an ONNX file.
const GRAPH: u64 = 7;
const FACTS: u64 = 14;
const NODE: u64 = 1;
const CONSTANT: u64 = 5;
const INPUT: u64 = 11;
const OUTPUT: u64 = 12;
const NAME: u64 = 1;

/// Turns the downloaded `voice` into `<name>.onnx` in `folder`, with the files it needs there.
pub fn install(voice: &[u8], name: &str, gain_db: f32, folder: &Path) -> Result<()> {
    let labelled = label(voice, name, gain_db).context("This is not a mesm-tts voice")?;
    std::fs::write(folder.join(format!("{name}.onnx")), labelled)?;
    std::fs::write(folder.join("tokens.txt"), TOKENS)?;
    std::fs::write(folder.join("voices.bin"), vec![0; STYLES])?;
    Ok(())
}

fn label(voice: &[u8], name: &str, gain_db: f32) -> Option<Vec<u8>> {
    let mut model = Vec::with_capacity(voice.len() + 2048);
    let mut found = false;
    for field in fields(voice)? {
        match field.number {
            GRAPH => {
                found = true;
                put(&mut model, GRAPH, &graph(&voice[field.content])?);
            }
            FACTS => {}
            _ => model.extend(&voice[field.whole]),
        }
    }
    let gain = gain_db.to_string();
    for (key, value) in [
        ("model_type", "kokoro"),
        ("language", "English"),
        ("has_espeak", "1"),
        ("sample_rate", "24000"),
        ("version", "2"),
        ("voice", "en-us"),
        ("style_dim", "510,1,256"),
        ("n_speakers", "1"),
        ("speaker_names", name),
        ("id2speaker", &format!("0->{name}")),
        ("speaker2id", &format!("{name}->0")),
        ("gain_db", &gain),
        ("maintainer", "mesmer.tools"),
        ("model_url", "https://huggingface.co/mesmertech/mesm-tts"),
        ("comment", "mesm-tts, labelled for sherpa-onnx"),
    ] {
        let mut fact = Vec::new();
        put(&mut fact, 1, key.as_bytes());
        put(&mut fact, 2, value.as_bytes());
        put(&mut model, FACTS, &fact);
    }
    found.then_some(model)
}

fn graph(bytes: &[u8]) -> Option<Vec<u8>> {
    const FLOAT: u64 = 1;
    const WHOLE_NUMBER: u64 = 7;
    /// What the voice calls its sounds. The input of that name is made from sherpa's.
    const SOUNDS: &str = "input_ids";
    let fields = fields(bytes)?;
    let of = |number: u64| fields.iter().filter(move |field| field.number == number);
    let is_sounds = |field: &Field| {
        let input = &bytes[field.content.clone()];
        let inside = self::fields(input).unwrap_or_default();
        let mut names = inside.iter().filter(|one| one.number == NAME);
        names.any(|name| &input[name.content.clone()] == SOUNDS.as_bytes())
    };
    let mut graph = Vec::with_capacity(bytes.len() + 128 * 1024);
    let rounds = sounds::rounds(&sounds::Signs::read(TOKENS)?);
    let (steps, constants) = sounds::steps(&rounds, "tokens", SOUNDS);
    for step in steps {
        put(&mut graph, NODE, &step);
    }
    for constant in constants {
        put(&mut graph, CONSTANT, &constant);
    }
    if !of(INPUT).any(is_sounds) {
        return None;
    }
    put(&mut graph, INPUT, &value("tokens", WHOLE_NUMBER, &[1, -1]));
    put(&mut graph, INPUT, &value("style", FLOAT, &[1, 256]));
    for field in &fields {
        let sounds = field.number == INPUT && is_sounds(field);
        if field.number != OUTPUT && !sounds {
            graph.extend(&bytes[field.whole.clone()]);
        }
    }
    // Everything behind each other in one row.
    let mut node = Vec::new();
    put(&mut node, 1, b"waveform");
    put(&mut node, 1, b"signs_none");
    put(&mut node, 2, b"audio");
    put(&mut node, 3, b"flatten_audio");
    put(&mut node, 4, b"Reshape");
    put(&mut graph, NODE, &node);
    put(&mut graph, OUTPUT, &value("audio", FLOAT, &[-1]));
    Some(graph)
}

/// Describes an input or output. A negative size is one that is not known before.
fn value(name: &str, kind: u64, sizes: &[i64]) -> Vec<u8> {
    let mut shape = Vec::new();
    for size in sizes {
        let mut one = Vec::new();
        match u64::try_from(*size) {
            Ok(size) => number(&mut one, 1, size),
            Err(_) => put(&mut one, 2, b"n"),
        }
        put(&mut shape, 1, &one);
    }
    let mut tensor = Vec::new();
    number(&mut tensor, 1, kind);
    put(&mut tensor, 2, &shape);
    let mut described = Vec::new();
    put(&mut described, 1, &tensor);
    let mut result = Vec::new();
    put(&mut result, NAME, name.as_bytes());
    put(&mut result, 2, &described);
    result
}

struct Field {
    number: u64,
    /// With its number and size.
    whole: Range<usize>,
    /// Empty for a plain number.
    content: Range<usize>,
}
/// The fields of a protobuf message, which is what ONNX files are.
fn fields(bytes: &[u8]) -> Option<Vec<Field>> {
    let mut all = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let tag = varint(bytes, &mut at)?;
        let content = match tag & 7 {
            0 => {
                varint(bytes, &mut at)?;
                at..at
            }
            1 => at + 8..at + 8,
            2 => {
                let size = usize::try_from(varint(bytes, &mut at)?).ok()?;
                at..at.checked_add(size)?
            }
            5 => at + 4..at + 4,
            _ => return None,
        };
        at = content.end;
        if at > bytes.len() {
            return None;
        }
        all.push(Field {
            number: tag >> 3,
            whole: start..at,
            content,
        });
    }
    Some(all)
}
fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Some(value);
        }
    }
    None
}
fn write_varint(to: &mut Vec<u8>, mut value: u64) {
    while value > 127 {
        to.push(value as u8 | 128);
        value >>= 7;
    }
    to.push(value as u8);
}
fn number(to: &mut Vec<u8>, field: u64, value: u64) {
    write_varint(to, field << 3);
    write_varint(to, value);
}
fn put(to: &mut Vec<u8>, field: u64, content: &[u8]) {
    write_varint(to, field << 3 | 2);
    write_varint(to, content.len() as u64);
    to.extend(content);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A network with the names that these voices have, and nothing that computes.
    fn voice() -> Vec<u8> {
        let mut node = Vec::new();
        put(&mut node, 1, b"input_ids");
        put(&mut node, 2, b"waveform");
        put(&mut node, 4, b"Fixture");
        let mut graph = Vec::new();
        put(&mut graph, NODE, &node);
        put(&mut graph, INPUT, &value("input_ids", 7, &[1, -1]));
        put(&mut graph, INPUT, &value("speed", 1, &[1]));
        put(&mut graph, OUTPUT, &value("waveform", 1, &[1, -1]));
        let mut model = Vec::new();
        number(&mut model, 1, 8);
        put(&mut model, GRAPH, &graph);
        model
    }

    #[test]
    fn a_labelled_voice_is_a_kokoro_voice_with_the_inputs_in_sherpas_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        install(&voice(), "Ann", 2.5, path).unwrap();
        std::fs::create_dir(path.join("espeak-ng-data")).unwrap();
        let found = reader_core::own::Voice::find(path, Some("Ann.onnx")).unwrap();
        assert_eq!(found.kind, reader_core::own::Kind::Kokoro);
        assert_eq!((found.speakers, found.gain_db), (vec!["Ann".into()], 2.5));

        let model = std::fs::read(path.join("Ann.onnx")).unwrap();
        let part = |bytes: &[u8], number| -> Vec<Vec<u8>> {
            let all = fields(bytes).unwrap().into_iter();
            all.filter(|field| field.number == number)
                .map(|field| bytes[field.content].to_vec())
                .collect()
        };
        let graph = &part(&model, GRAPH)[0];
        let names = |number| -> Vec<String> {
            let all = part(graph, number).into_iter();
            all.map(|one| String::from_utf8(part(&one, NAME).remove(0)).unwrap())
                .collect()
        };
        assert_eq!(names(INPUT), ["tokens", "style", "speed"]);
        assert_eq!(names(OUTPUT), ["audio"]);
        // The first step reads what sherpa sends, before the network and the row at the end.
        let nodes = names(NODE);
        assert_eq!(nodes[0], "tokens");
        assert_eq!(nodes[nodes.len() - 2..], ["input_ids", "waveform"]);
    }

    #[test]
    fn other_files_are_refused() {
        for bytes in [&b"<html>"[..], &[], &[58, 255, 255, 255, 1, 0]] {
            assert!(label(bytes, "Ann", 0.0).is_none());
        }
    }
}
