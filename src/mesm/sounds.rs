//! Writes sounds the way the mesm-tts voices learned them. They were trained on the signs of
//! misaki, a program that reads English, while sherpa sends those of eSpeak: "aɪ" for what misaki
//! writes as "I". The changes are the ones misaki makes when it asks eSpeak for a word. They run
//! as a few steps in front of the network, in the voice's own file.
use super::{number, put};
use std::collections::HashMap;

/// Signs that some change looks at. All others are one group, the first.
const GROUPS: usize = 32;
const KEEP: i64 = -2;
const NOTHING: i64 = -1;
/// Signs of no language, which only pass from one round to the next.
const FINAL_L: char = 'ʨ';

/// One round over the signs, two at a time.
pub struct Round {
    /// Group of each sign.
    groups: Vec<i64>,
    /// By the groups of a sign and the next one: what to write for it, up to two signs.
    first: Vec<i64>,
    second: Vec<i64>,
    /// By the groups of the sign before and this one: whether it was part of that.
    taken: Vec<i64>,
}

pub struct Signs(HashMap<char, i64>);
impl Signs {
    pub fn read(tokens: &str) -> Option<Self> {
        let all = tokens.lines().map(|line| {
            let (sign, number) = line.rsplit_once(' ')?;
            Some((sign.chars().next().unwrap_or(' '), number.parse().ok()?))
        });
        all.collect::<Option<_>>().map(Self)
    }
    fn number(&self, sign: char) -> i64 {
        // Both ends of a sentence are marked with 0.
        if sign == '$' {
            0
        } else {
            self.0[&sign]
        }
    }
}

struct Builder<'a> {
    signs: &'a Signs,
    known: Vec<char>,
    round: Round,
}
impl<'a> Builder<'a> {
    fn new(signs: &'a Signs) -> Self {
        let most = signs.0.values().max().copied().unwrap_or(0) as usize + 1;
        Self {
            signs,
            known: Vec::new(),
            round: Round {
                groups: vec![0; most],
                first: vec![KEEP; GROUPS * GROUPS],
                second: vec![NOTHING; GROUPS * GROUPS],
                taken: vec![0; GROUPS * GROUPS],
            },
        }
    }
    fn group(&mut self, sign: char) -> usize {
        let at = self.known.iter().position(|known| *known == sign);
        let at = at.unwrap_or_else(|| {
            self.known.push(sign);
            self.known.len() - 1
        });
        assert!(at + 1 < GROUPS, "more signs than groups");
        self.round.groups[self.signs.number(sign) as usize] = at as i64 + 1;
        at + 1
    }
    fn write(&mut self, cell: usize, to: &str) {
        let mut to = to.chars().map(|sign| self.signs.number(sign));
        self.round.first[cell] = to.next().unwrap_or(NOTHING);
        self.round.second[cell] = to.next().unwrap_or(NOTHING);
    }
    /// `from` wherever it stands. Call these before those that look at the next sign.
    fn alone(&mut self, from: char, to: &str) {
        let from = self.group(from);
        for next in 0..GROUPS {
            self.write(from * GROUPS + next, to);
        }
    }
    /// `from` when `next` follows, which stays.
    fn before(&mut self, from: char, next: char, to: &str) {
        let cell = self.group(from) * GROUPS + self.group(next);
        self.write(cell, to);
    }
    /// Both together.
    fn pair(&mut self, from: char, next: char, to: &str) {
        self.before(from, next, to);
        let cell = self.group(from) * GROUPS + self.group(next);
        self.round.taken[cell] = 1;
    }
}

pub fn rounds(signs: &Signs) -> [Round; 2] {
    let mut one = Builder::new(signs);
    one.before('ː', 'ɹ', "");
    one.before('ʔ', 'n', "tᵊ");
    one.before('ɚ', 'ɹ', "ə");
    for end in [
        ' ', '$', '.', ',', '!', '?', ';', ':', '…', '—', '"', '”', ')',
    ] {
        one.before('l', end, "ʨ");
    }
    one.before(' ', '$', "");

    let mut two = Builder::new(signs);
    for (from, to) in [
        ('ː', ""),
        ('\u{303}', ""),
        ('ɚ', "əɹ"),
        ('ɐ', "ə"),
        ('r', "ɹ"),
        ('x', "k"),
        ('ç', "k"),
        ('o', "ɔ"),
        ('e', "A"),
        ('ɾ', "T"),
        ('ʔ', "t"),
        (FINAL_L, "l"),
    ] {
        two.alone(from, to);
    }
    // The word "a".
    two.before('ɐ', ' ', "ɐ");
    for (from, next, to) in [
        ('a', 'ɪ', "I"),
        ('a', 'ʊ', "W"),
        ('e', 'ɪ', "A"),
        ('o', 'ʊ', "O"),
        ('ɔ', 'ɪ', "Y"),
        ('d', 'ʒ', "ʤ"),
        ('t', 'ʃ', "ʧ"),
        ('ɪ', 'ə', "iə"),
        ('ɜ', 'ː', "ɜɹ"),
        ('ə', FINAL_L, "ᵊl"),
    ] {
        two.pair(from, next, to);
    }
    [one.round, two.round]
}

/// Whole numbers that the steps use, as a constant of the network.
fn constant(name: &str, values: &[i64]) -> Vec<u8> {
    const WHOLE_NUMBER: u64 = 7;
    let mut result = Vec::new();
    number(&mut result, 1, values.len() as u64);
    number(&mut result, 2, WHOLE_NUMBER);
    put(&mut result, 8, name.as_bytes());
    let bytes: Vec<u8> = values.iter().flat_map(|one| one.to_le_bytes()).collect();
    put(&mut result, 9, &bytes);
    result
}
fn step(kind: &str, inputs: &[String], output: &str, axis: Option<i64>) -> Vec<u8> {
    const WHOLE_NUMBER: u64 = 2;
    let mut result = Vec::new();
    for input in inputs {
        put(&mut result, 1, input.as_bytes());
    }
    put(&mut result, 2, output.as_bytes());
    put(&mut result, 3, output.as_bytes());
    put(&mut result, 4, kind.as_bytes());
    if let Some(axis) = axis {
        let mut attribute = Vec::new();
        put(&mut attribute, 1, b"axis");
        number(&mut attribute, 3, axis as u64);
        number(&mut attribute, 20, WHOLE_NUMBER);
        put(&mut result, 5, &attribute);
    }
    result
}

/// The steps that turn the input `from` into `to`, and the constants for them.
pub fn steps(rounds: &[Round], from: &str, to: &str) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let mut steps = Vec::new();
    let mut constants = Vec::new();
    for (name, values) in [
        ("signs_none", vec![-1]),
        ("signs_keep", vec![KEEP]),
        ("signs_zero", vec![0]),
        ("signs_one", vec![1]),
        ("signs_last", vec![i64::MAX]),
        ("signs_groups", vec![GROUPS as i64]),
    ] {
        constants.push(constant(name, &values));
    }
    let shared = |name: &str| format!("signs_{name}");
    steps.push(step(
        "Reshape",
        &[from.into(), shared("none")],
        "signs_0",
        None,
    ));
    for (index, round) in rounds.iter().enumerate() {
        let of = |name: &str| format!("signs_{index}_{name}");
        for (name, values) in [
            ("group", &round.groups),
            ("first", &round.first),
            ("second", &round.second),
            ("taken", &round.taken),
        ] {
            constants.push(constant(&of(name), values));
        }
        let now = format!("signs_{index}");
        let mut add = |kind: &str, inputs: &[String], output: &str, axis| {
            steps.push(step(kind, inputs, &of(output), axis));
        };
        add(
            "Slice",
            &[now.clone(), shared("one"), shared("last")],
            "rest",
            None,
        );
        add("Concat", &[of("rest"), shared("zero")], "next", Some(0));
        add(
            "Slice",
            &[now.clone(), shared("zero"), shared("none")],
            "start",
            None,
        );
        add("Concat", &[shared("zero"), of("start")], "before", Some(0));
        for (sign, group) in [
            (now.clone(), "of_this"),
            (of("next"), "of_next"),
            (of("before"), "of_before"),
        ] {
            add("Gather", &[of("group"), sign], group, Some(0));
        }
        add("Mul", &[of("of_this"), shared("groups")], "row", None);
        add("Add", &[of("row"), of("of_next")], "cell", None);
        add("Mul", &[of("of_before"), shared("groups")], "old_row", None);
        add("Add", &[of("old_row"), of("of_this")], "old_cell", None);
        add("Gather", &[of("first"), of("cell")], "found", Some(0));
        add("Gather", &[of("second"), of("cell")], "extra", Some(0));
        add("Gather", &[of("taken"), of("old_cell")], "was", Some(0));
        add("Equal", &[of("found"), shared("keep")], "same", None);
        add("Where", &[of("same"), now, of("found")], "written", None);
        add("Equal", &[of("was"), shared("one")], "gone", None);
        for (from, to) in [("written", "left"), ("extra", "right")] {
            add("Where", &[of("gone"), shared("none"), of(from)], to, None);
        }
        for (from, to) in [("left", "left_column"), ("right", "right_column")] {
            add("Unsqueeze", &[of(from), shared("one")], to, None);
        }
        add(
            "Concat",
            &[of("left_column"), of("right_column")],
            "columns",
            Some(1),
        );
        add("Reshape", &[of("columns"), shared("none")], "row_of", None);
        add(
            "GreaterOrEqual",
            &[of("row_of"), shared("zero")],
            "real",
            None,
        );
        let done = format!("signs_{}", index + 1);
        steps.push(step(
            "Compress",
            &[of("row_of"), of("real")],
            &done,
            Some(0),
        ));
    }
    let last = format!("signs_{}", rounds.len());
    steps.push(step("Unsqueeze", &[last, shared("zero")], to, None));
    (steps, constants)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the steps compute.
    fn run(rounds: &[Round], signs: &[i64]) -> Vec<i64> {
        let mut now = signs.to_vec();
        for round in rounds {
            let group = |at: Option<usize>| {
                let sign = at.and_then(|at| now.get(at)).copied().unwrap_or(0);
                round.groups[sign as usize] as usize
            };
            let mut written = Vec::new();
            for (at, sign) in now.iter().enumerate() {
                let this = group(Some(at));
                if round.taken[group(at.checked_sub(1)) * GROUPS + this] == 1 {
                    continue;
                }
                let cell = this * GROUPS + group(Some(at + 1));
                let first = round.first[cell];
                written.push(if first == KEEP { *sign } else { first });
                written.push(round.second[cell]);
            }
            now = written.into_iter().filter(|sign| *sign >= 0).collect();
        }
        now
    }

    #[test]
    fn espeaks_signs_become_those_the_voices_learned() {
        let signs = Signs::read(super::super::TOKENS).unwrap();
        let rounds = rounds(&signs);
        for (espeak, misaki) in [
            ("aɪm tˈaɪpɪŋ. ", "Im tˈIpɪŋ."),
            ("sˈɑːɹi, nˈaʊ", "sˈɑɹi, nˈW"),
            ("tɹˈeɪn ˈoʊ", "tɹˈAn ˈO"),
            ("ɐ bˈɛɾɚ bˈɜːd", "ɐ bˈɛTəɹ bˈɜɹd"),
            ("stˈɜːɹɪŋ", "stˈɜɹɪŋ"),
            ("mˈɛʒɚɹ ʌv", "mˈɛʒəɹ ʌv"),
            ("tʃˈuːz dʒˈʌdʒ bˈɔɪ", "ʧˈuz ʤˈʌʤ bˈY"),
            ("bˈʌʔn", "bˈʌtᵊn"),
            ("lˈɪɾəl, ɐlˈoʊn", "lˈɪTᵊl, əlˈOn"),
            ("fˈaɪɚ mˈoːɹ", "fˈIəɹ mˈɔɹ"),
        ] {
            let mut given = vec![0];
            given.extend(espeak.chars().map(|sign| signs.number(sign)));
            given.push(0);
            let result = run(&rounds, &given);
            let sign = |number: &i64| signs.0.iter().find(|(_, one)| *one == number);
            let result: String = result.iter().filter_map(|one| Some(sign(one)?.0)).collect();
            assert_eq!(result, misaki);
        }
    }
}
