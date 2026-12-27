//! Words: which there are, how likely each is after the ones before it, and what a typed one was
//! probably meant to be. The Android keyboard's engine, for its word lists and models, without
//! what it learns about its user. The keyboard in VR and the typing box both suggest from here.
use anyhow::{ensure, Context, Result};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// The word lists: beside the program when it is installed, in the source folder otherwise.
pub fn folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let beside = program.with_file_name("words");
    let source = |folder: &Path| folder.join("android/keyboard/src/main/assets/dict");
    std::iter::once(beside)
        .chain(program.ancestors().map(source))
        .find(|folder| folder.join("en_words.txt").is_file())
}

/// The word at the end of a text, as far as it is typed.
pub fn typing(text: &str) -> &str {
    let from = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphabetic() || *c == '\'')
        .last()
        .map_or(text.len(), |(at, _)| at);
    text[from..].trim_start_matches('\'')
}

/// The words of a text, without what is part of a name, an address or a number.
pub fn words_in(text: &str) -> Vec<Range<usize>> {
    let part = |c: char| c.is_alphabetic() || c == '\'';
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find(part).map(|at| from + at) {
        let end = text[start..]
            .find(|c| !part(c))
            .map_or(text.len(), |at| start + at);
        from = end;
        let glue = |c: char| c.is_numeric() || "@#_/\\&".contains(c);
        let mut after = text[end..].chars();
        let next = after.next();
        // "example.com" and "1.5k", but not the end of a sentence.
        let dot = |c: Option<char>, beyond: Option<char>| {
            c.is_some_and(|c| ".:".contains(c)) && beyond.is_some_and(char::is_alphanumeric)
        };
        let mut before = text[..start].chars().rev();
        let last = before.next();
        if next.is_some_and(glue)
            || last.is_some_and(glue)
            || dot(next, after.next())
            || dot(last, before.next())
        {
            continue;
        }
        let word = text[start..end].trim_matches('\'');
        if !word.is_empty() {
            let start =
                start + text[start..end].len() - text[start..end].trim_start_matches('\'').len();
            found.push(start..start + word.len());
        }
    }
    found
}

/// Sounds and chat words that no word list has, and that are meant as they are written.
const SOUNDS: &str = "hm hmm mhm mm mmm uh um uhm huh hah heh hehe haha teehee shh psst pfft tsk ew eww \
    aw aww ow oww ooh aah ahh ohh oof oops whoops phew whew yay yeet nah yep yup nope blep mlem bleh \
    meh mew nya nyan rawr grr brr boop owo uwu sus bruh welp whoa woah gah argh ugh yikes \
    ايش وش ليش وين شلون شلونك هسه ياخي يلا مو مب زين كيفك هلا هاه اوه";

/// Whether it is written for its sound, such as "nooo" and "haha".
fn is_sound(folded: &str) -> bool {
    let letters: Vec<char> = folded.chars().collect();
    let long = letters
        .windows(3)
        .any(|three| three.iter().all(|c| *c == three[0]));
    let again = letters.len() >= 4 && letters.iter().skip(2).zip(&letters).all(|(a, b)| a == b);
    long || again
}

/// How the words that are never offered are written in their list (FNV-1a over UTF-16).
fn hash(folded: &str) -> u64 {
    folded
        .encode_utf16()
        .fold(0xcbf2_9ce4_8422_2325, |hash, unit| {
            (hash ^ u64::from(unit)).wrapping_mul(0x100_0000_01b3)
        })
}

/// Letters as small numbers: Latin a..z at 0..26 and Arabic from [`ARABIC`]. Slot 26 is no letter.
pub const LETTERS: usize = 60;
const ARABIC: usize = 27;
const ARABIC_LETTERS: &str = "ءؤئابةتثجحخدذرزسشصضطظعغفقكلمنهوىي";

pub fn letter(c: char) -> Option<usize> {
    match c {
        'a'..='z' => Some(c as usize - 'a' as usize),
        _ => ARABIC_LETTERS
            .chars()
            .position(|other| other == c)
            .map(|at| ARABIC + at),
    }
}

/// The form a word is looked up by: lowercase, and Arabic without the hamza many people leave out.
pub fn is_arabic(c: char) -> bool {
    ('\u{600}'..'\u{780}').contains(&c)
}
pub fn fold(word: &str) -> String {
    word.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ؤ' => 'و',
            'ئ' => 'ي',
            c => c,
        })
        .collect()
}

/// The keys a word is swiped over: no apostrophes, repeated letters once, accents on their letter.
pub fn keys(folded: &str) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(folded.len());
    let mut push = |slot: usize| {
        if out.last() != Some(&(slot as u8)) {
            out.push(slot as u8);
        }
    };
    for c in folded.chars() {
        if c == '\'' {
            continue;
        }
        if let Some(slot) = letter(c) {
            push(slot);
            continue;
        }
        let whole = match c {
            'ß' => "ss",
            'æ' => "ae",
            'œ' => "oe",
            'ø' => "o",
            'ł' => "l",
            _ => "",
        };
        let before = whole.len();
        let mut found = before > 0;
        whole.chars().filter_map(letter).for_each(&mut push);
        if !found {
            for base in c.nfd().filter(char::is_ascii_lowercase) {
                push(letter(base)?);
                found = true;
            }
        }
        if !found {
            return None;
        }
    }
    Some(out)
}

/// Many short strings in one piece of memory.
#[derive(Default)]
struct Strings {
    text: String,
    ends: Vec<u32>,
}
impl Strings {
    fn push(&mut self, text: &str) {
        self.text.push_str(text);
        self.ends.push(self.text.len() as u32);
    }
    fn get(&self, at: usize) -> &str {
        let start = if at == 0 { 0 } else { self.ends[at - 1] };
        &self.text[start as usize..self.ends[at] as usize]
    }
}

/// What comes before a word: the start of a sentence, a word nobody knows, or a word of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Before {
    #[default]
    Start,
    Unknown,
    Word(u32),
}
/// The two words before, the nearer one last.
pub type Behind = (Before, Before);

/// Which words followed one word or a pair of words, and how often.
#[derive(Default)]
struct Followers {
    total: Vec<u32>,
    types: Vec<u32>,
    /// Counts left after rare ones were dropped.
    kept: Vec<u64>,
    starts: Vec<u32>,
    words: Vec<u32>,
    counts: Vec<u32>,
}
impl Followers {
    fn read(&mut self, bytes: &mut Bytes) -> Result<()> {
        self.total.push(bytes.varint()? as u32);
        self.types.push(bytes.varint()? as u32);
        self.starts.push(self.words.len() as u32);
        let (mut word, mut kept) = (0, 0);
        for _ in 0..bytes.varint()? {
            word += bytes.varint()? as u32;
            let count = bytes.varint()? as u32;
            self.words.push(word);
            self.counts.push(count);
            kept += u64::from(count);
        }
        self.kept.push(kept);
        Ok(())
    }
    fn range(&self, at: usize) -> std::ops::Range<usize> {
        let end = self.starts.get(at + 1).copied();
        self.starts[at] as usize..end.map_or(self.words.len(), |end| end as usize)
    }
    /// The likelihood of `word` here, mixed with `rest`, its likelihood when less is known.
    fn likelihood(&self, at: usize, word: u32, rest: f64) -> f64 {
        let (total, types) = (f64::from(self.total[at]), f64::from(self.types[at]));
        if total <= 0.0 || types <= 0.0 {
            return rest;
        }
        let range = self.range(at);
        let count = match self.words[range.clone()].binary_search(&word) {
            Ok(found) if word != 0 => f64::from(self.counts[range.start + found]),
            _ => 0.0,
        };
        (count + (total - self.kept[at] as f64 + types) * rest) / (total + types)
    }
}

pub struct Words {
    spelled: Strings,
    folded: Strings,
    tiers: Vec<u8>,
    /// Numbers of the language model, 0 for a word it does not have.
    ids: Vec<u32>,
    /// The first word of the list for each number of the language model.
    of_id: Vec<u32>,
    /// -ln of how common each word is.
    cost: Vec<f32>,
    after_one: Followers,
    pairs: Vec<u64>,
    after_two: Followers,
    /// Known, but never offered: what people write in chats.
    meant: HashSet<String>,
}

fn weight(tier: u8) -> f64 {
    match tier {
        ..=10 => 1.0,
        11..=20 => 0.45,
        21..=35 => 0.18,
        36..=40 => 0.08,
        41..=50 => 0.03,
        51..=69 => 0.01,
        _ => 0.003,
    }
}
/// How strongly an unlikely slip counts against a common word.
const SLIP: f64 = 8.0;
/// How likely a correction must be before it beats a word that may be meant as typed.
const KEEP: f64 = 2e-8;
/// How much likelier "can't" must be than "cant" to replace it.
const CONTRACTION: f64 = 20.0;
/// How much the words before count against how common a word is.
const CONTEXT: f64 = 0.75;

impl Words {
    /// `language` is "en" or "ar".
    pub fn load(folder: &Path, language: &str) -> Result<Self> {
        let read = |name: String| {
            std::fs::read(folder.join(&name)).with_context(|| format!("reading {name}"))
        };
        let list = String::from_utf8(read(format!("{language}_words.txt"))?)?;
        let blocked = std::fs::read_to_string(folder.join("blocked.txt")).unwrap_or_default();
        let model = read(format!("{language}_ngrams.bin"))?;
        let mut words = Self::new(&list, &blocked, &model)?;
        let chat = std::fs::read_to_string(folder.join("pack_slang.txt")).unwrap_or_default();
        let chat = chat.lines().filter_map(|line| line.split('\t').next());
        words.meant.extend(chat.map(fold));
        Ok(words)
    }

    pub fn new(list: &str, blocked: &str, model: &[u8]) -> Result<Self> {
        let blocked: std::collections::HashSet<u64> = blocked
            .lines()
            .filter_map(|line| u64::from_str_radix(line.trim(), 16).ok())
            .collect();
        let mut entries: Vec<(String, u8, &str)> = list
            .lines()
            .filter_map(|line| {
                let (word, tier) = line.split_once('\t')?;
                Some((fold(word), tier.trim().parse().unwrap_or(60), word))
            })
            .filter(|(folded, ..)| !folded.is_empty() && !blocked.contains(&hash(folded)))
            .collect();
        // Of several spellings the one to write comes first: common, then without capitals.
        entries.sort_by(|a, b| (&a.0, a.1, a.2 != a.0, a.2).cmp(&(&b.0, b.1, b.2 != b.0, b.2)));
        let mut words = Self {
            spelled: Strings::default(),
            folded: Strings::default(),
            tiers: Vec::with_capacity(entries.len()),
            ids: vec![0; entries.len()],
            of_id: Vec::new(),
            cost: Vec::new(),
            after_one: Followers::default(),
            pairs: Vec::new(),
            after_two: Followers::default(),
            meant: SOUNDS.split_whitespace().map(fold).collect(),
        };
        for (folded, tier, spelled) in &entries {
            words.folded.push(folded);
            words.spelled.push(spelled);
            words.tiers.push(*tier);
        }
        drop(entries);
        words.read_model(&mut Bytes(model))?;
        Ok(words)
    }

    fn read_model(&mut self, bytes: &mut Bytes) -> Result<()> {
        ensure!(bytes.take(4)? == b"SDNG", "not a word model");
        let version = bytes.int()?;
        ensure!((1..=2).contains(&version), "unknown word model version");
        let count = bytes.int()? as usize;
        let mut seen = vec![0u32; count + 1];
        self.of_id = vec![u32::MAX; count + 1];
        for id in 1..=count {
            let word = bytes.text()?;
            seen[id] = bytes.varint()? as u32;
            let Some(first) = self.find(&word) else {
                continue;
            };
            self.of_id[id] = first as u32;
            for at in first..self.len() {
                if self.folded.get(at) != word {
                    break;
                }
                self.ids[at] = id as u32;
            }
        }
        let total = bytes.varint()? as f64;
        for _ in 0..=count {
            self.after_one.read(bytes)?;
        }
        if version == 2 {
            for _ in 0..bytes.varint()? {
                let (first, second) = (bytes.varint()?, bytes.varint()?);
                self.pairs.push(first << 32 | second);
                self.after_two.read(bytes)?;
            }
        }
        // A word the model never saw still has the likelihood of its place in the list.
        let guess = |tier: u8| 2.0 * weight(tier);
        let all = total + self.tiers.iter().map(|tier| guess(*tier)).sum::<f64>();
        self.cost = (self.ids.iter().zip(&self.tiers))
            .map(|(id, tier)| {
                let count = if *id == 0 { 0 } else { seen[*id as usize] };
                -((f64::from(count) + guess(*tier)) / all).ln() as f32
            })
            .collect();
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.tiers.len()
    }
    pub fn is_empty(&self) -> bool {
        self.tiers.is_empty()
    }
    pub fn spelled(&self, at: usize) -> &str {
        self.spelled.get(at)
    }
    pub fn folded(&self, at: usize) -> &str {
        self.folded.get(at)
    }
    pub fn cost(&self, at: usize) -> f32 {
        self.cost[at]
    }

    fn lower_bound(&self, before: impl Fn(&str) -> bool) -> usize {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let middle = (low + high) / 2;
            if before(self.folded.get(middle)) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }
    /// The first spelling of a folded word.
    pub fn find(&self, folded: &str) -> Option<usize> {
        let at = self.lower_bound(|word| word < folded);
        (at < self.len() && self.folded.get(at) == folded).then_some(at)
    }
    pub fn before(&self, word: &str) -> Before {
        self.find(&fold(word))
            .map_or(Before::Unknown, |at| Before::Word(at as u32))
    }

    fn id(&self, before: Before) -> Option<u32> {
        match before {
            Before::Start => Some(0),
            Before::Unknown => None,
            Before::Word(at) => Some(self.ids[at as usize]).filter(|id| *id != 0),
        }
    }
    fn pair(&self, behind: Behind) -> Option<usize> {
        let (first, second) = (self.id(behind.0)?, self.id(behind.1)?);
        if second == 0 {
            return None;
        }
        self.pairs
            .binary_search(&(u64::from(first) << 32 | u64::from(second)))
            .ok()
    }
    /// -ln of how likely the word is after the ones before it.
    pub fn cost_after(&self, at: usize, behind: Behind) -> f32 {
        let alone = (-f64::from(self.cost[at])).exp();
        let Some(one) = self.id(behind.1) else {
            return self.cost[at];
        };
        let word = self.ids[at];
        let mut likely = self.after_one.likelihood(one as usize, word, alone);
        if let Some(pair) = self.pair(behind) {
            likely = self.after_two.likelihood(pair, word, likely);
        }
        -likely.ln() as f32
    }

    /// The two words before the one being written at the end of a text.
    pub fn behind(&self, text: &str) -> Behind {
        let mut found = [Before::Start; 2];
        let mut rest = text[..text.len() - typing(text).len()].trim_end();
        for place in found.iter_mut().rev() {
            let word = rest.rsplit(char::is_whitespace).next().unwrap_or_default();
            if word.is_empty() || word.ends_with(['.', '!', '?', '؟', '…']) {
                break;
            }
            *place = self.before(word.trim_matches(|c: char| !c.is_alphanumeric()));
            rest = rest[..rest.len() - word.len()].trim_end();
        }
        found.into()
    }
    /// What may come at the end of a text: the word being typed, or the next one after a space.
    pub fn after(&self, text: &str, limit: usize) -> Vec<String> {
        let behind = self.behind(text);
        match typing(text) {
            "" => self.next(behind, limit),
            typed => self.suggest(typed, behind, limit),
        }
    }

    /// The words most likely to come next.
    pub fn next(&self, behind: Behind, limit: usize) -> Vec<String> {
        let Some(one) = self.id(behind.1) else {
            return Vec::new();
        };
        let mut found: Vec<u32> = self.after_one.words[self.after_one.range(one as usize)].to_vec();
        if let Some(pair) = self.pair(behind) {
            found.extend(&self.after_two.words[self.after_two.range(pair)]);
        }
        found.sort_unstable();
        found.dedup();
        let mut ranked: Vec<(f32, usize)> = found
            .into_iter()
            .map(|id| self.of_id[id as usize])
            .filter(|at| *at != u32::MAX)
            .map(|at| (self.cost_after(at as usize, behind), at as usize))
            .collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
        ranked
            .into_iter()
            .take(limit)
            .map(|(_, at)| self.spelled(at).to_owned())
            .collect()
    }

    fn likely(&self, at: usize, behind: Behind) -> f64 {
        let cost = CONTEXT * f64::from(self.cost_after(at, behind))
            + (1.0 - CONTEXT) * f64::from(self.cost[at]);
        (-cost).exp()
    }

    /// Words that begin as typed, and words it may be a slip of. The best one that keeps what was
    /// typed comes first.
    pub fn suggest(&self, typed: &str, behind: Behind, limit: usize) -> Vec<String> {
        let folded = fold(typed);
        if folded.is_empty() {
            return Vec::new();
        }
        let letters = folded.chars().count();
        let mut whole: Vec<(f64, usize)> = Vec::new();
        for at in self.lower_bound(|word| word < folded.as_str())..self.len() {
            let word = self.folded.get(at);
            if !word.starts_with(&folded) {
                break;
            }
            let more = word.chars().count() - letters;
            let near = if more == 0 {
                3.0
            } else {
                1.0 / (1.0 + 0.35 * more as f64)
            };
            whole.push((self.likely(at, behind) * near, at));
        }
        whole.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut rest = whole.split_off(whole.len().min(1));
        rest.truncate(limit);
        if self.find(&folded).is_none() || !self.has_plain(&folded) {
            rest.extend(self.slips(&folded, behind));
        } else if let Some(at) = self.contraction(&folded) {
            rest.push((self.likely(at, behind), at));
        }
        rest.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<String> = Vec::new();
        for (_, at) in whole.into_iter().chain(rest) {
            let word = with_case_of(typed, self.spelled(at));
            if !out.iter().any(|other| fold(other) == fold(&word)) {
                out.push(word);
            }
            if out.len() == limit {
                break;
            }
        }
        out
    }

    /// Whether the word is written without capitals too, unlike a name.
    fn has_plain(&self, folded: &str) -> bool {
        let Some(first) = self.find(folded) else {
            return false;
        };
        (first..self.len())
            .take_while(|at| self.folded(*at) == folded)
            .any(|at| self.spelled(at) == folded || !folded.is_ascii())
    }
    fn contraction(&self, folded: &str) -> Option<usize> {
        if folded.contains('\'') || !folded.is_ascii() {
            return None;
        }
        (1..folded.len())
            .find_map(|cut| self.find(&format!("{}'{}", &folded[..cut], &folded[cut..])))
    }
    fn slips(&self, folded: &str, behind: Behind) -> Vec<(f64, usize)> {
        let typed: Vec<char> = folded.chars().collect();
        if typed.len() < 2 {
            return Vec::new();
        }
        let most = if typed.len() >= 6 { 2 } else { 1 };
        let mut word = Vec::new();
        let mut found = Vec::new();
        for at in 0..self.len() {
            // Bytes are quick to compare, and never fewer than letters.
            let text = self.folded.get(at);
            if text.len().abs_diff(folded.len()) > most * 2 {
                continue;
            }
            word.clear();
            word.extend(text.chars());
            if word.len().abs_diff(typed.len()) > most || !within(&typed, &word, most) {
                continue;
            }
            let first = if word[0] == typed[0] { 1.0 } else { 0.35 };
            let slip = (-SLIP * slip_cost(&typed, &word)).exp();
            found.push((self.likely(at, behind) * first * slip, at));
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.truncate(6);
        found
    }

    /// Whether it is right although the list does not have it.
    fn is_meant(&self, folded: &str) -> bool {
        // Arabic writes "and", "so", "with", "for", "like" and "the" as part of the next word.
        const JOINED: [&str; 11] = [
            "وال", "فال", "بال", "كال", "ال", "لل", "و", "ف", "ب", "ك", "ل",
        ];
        self.meant.contains(folded)
            || is_sound(folded)
            || self.find(folded).is_none()
                && JOINED.iter().any(|joined| {
                    let rest = folded.strip_prefix(joined).unwrap_or_default();
                    // A rare or short word is more likely a slip that happens to begin like this.
                    let common = |at: usize| self.tiers[at] <= 35;
                    rest.chars().count() >= 4 && self.find(rest).is_some_and(common)
                })
    }

    /// What Space should write instead of the typed word, if anything.
    pub fn correct(&self, typed: &str, behind: Behind) -> Option<String> {
        let folded = fold(typed);
        if folded.chars().count() < 2 || typed.chars().any(|c| !c.is_alphabetic() && c != '\'') {
            return None;
        }
        if self.is_meant(&folded) {
            return None;
        }
        // Capitals inside a word are meant.
        if typed.chars().skip(1).any(char::is_uppercase) {
            return None;
        }
        if self.has_plain(&folded) {
            let (typed_at, other) = (self.find(&folded)?, self.contraction(&folded)?);
            let ratio = self.likely(other, behind) / self.likely(typed_at, behind);
            return (ratio >= CONTRACTION).then(|| with_case_of(typed, self.spelled(other)));
        }
        if let Some(name) = self.find(&folded) {
            return Some(self.spelled(name).to_owned()).filter(|name| name != typed);
        }
        if let Some(at) = self.contraction(&folded) {
            return Some(with_case_of(typed, self.spelled(at)));
        }
        let (score, at) = *self
            .slips(&folded, behind)
            .iter()
            .find(|(_, at)| self.tiers[*at] <= 35)?;
        (score >= KEEP).then(|| with_case_of(typed, self.spelled(at)))
    }
}

/// "Hel" makes "Hello" and "HEL" makes "HELLO".
pub fn with_case_of(typed: &str, word: &str) -> String {
    let mut letters = typed.chars().filter(|c| c.is_alphabetic());
    let first = letters.next().is_some_and(char::is_uppercase);
    let mut rest = letters.peekable();
    if first && rest.peek().is_some() && rest.all(char::is_uppercase) {
        word.to_uppercase()
    } else if first {
        capital(word)
    } else {
        word.to_owned()
    }
}
pub fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Whether one word becomes the other with at most `most` letters changed, added, dropped or swapped.
fn within(a: &[char], b: &[char], most: usize) -> bool {
    let mut rows = [[0u8; 40]; 3];
    if b.len() + 1 > rows[0].len() || a.len() + 1 > rows[0].len() {
        return false;
    }
    for (at, cell) in rows[1].iter_mut().enumerate() {
        *cell = at as u8;
    }
    for i in 1..=a.len() {
        let [before, last, now] = &mut rows;
        now[0] = i as u8;
        let mut best = now[0];
        for j in 1..=b.len() {
            let same = a[i - 1] == b[j - 1];
            let mut cost = (last[j] + 1)
                .min(now[j - 1] + 1)
                .min(last[j - 1] + u8::from(!same));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                cost = cost.min(before[j - 2] + 1);
            }
            now[j] = cost;
            best = best.min(cost);
        }
        if usize::from(best) > most {
            return false;
        }
        rows.rotate_left(1);
    }
    usize::from(rows[1][b.len()]) <= most
}

fn beside(a: char, b: char) -> bool {
    const ROWS: [&str; 6] = [
        "qwertyuiop",
        "asdfghjkl",
        "zxcvbnm",
        "ضصثقفغعهخحج",
        "شسيبلاتنمكط",
        "ذءؤرىةوزظد",
    ];
    let place = |c: char| {
        ROWS.iter().enumerate().find_map(|(row, letters)| {
            let at = letters.chars().position(|other| other == c)? as f32;
            let shift = if row < 3 { row as f32 * 0.5 } else { 0.0 };
            Some((row as i32, at + shift))
        })
    };
    let (Some(a), Some(b)) = (place(a), place(b)) else {
        return false;
    };
    (a.0 < 3) == (b.0 < 3) && (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1.0
}

/// How unlikely it is to type one word when the other was meant. The slips people make cost less.
fn slip_cost(typed: &[char], word: &[char]) -> f64 {
    let wide = word.len() + 1;
    let mut cost = vec![0.0; (typed.len() + 1) * wide];
    for i in 0..=typed.len() {
        cost[i * wide] = i as f64;
    }
    for (j, cell) in cost[..wide].iter_mut().enumerate() {
        *cell = j as f64 * 0.8;
    }
    for i in 1..=typed.len() {
        for j in 1..=word.len() {
            let (a, b) = (typed[i - 1], word[j - 1]);
            let wrong = if a == b {
                0.0
            } else if beside(a, b) {
                0.5
            } else {
                1.0
            };
            let extra = if i >= 2 && (typed[i - 2] == a || beside(typed[i - 2], a)) {
                0.6
            } else {
                1.0
            };
            let dropped = if b == '\'' {
                0.2
            } else if j >= 2 && word[j - 2] == b {
                0.4
            } else {
                0.8
            };
            let mut best = (cost[(i - 1) * wide + j - 1] + wrong)
                .min(cost[(i - 1) * wide + j] + extra)
                .min(cost[i * wide + j - 1] + dropped);
            if i > 1 && j > 1 && a == word[j - 2] && typed[i - 2] == b {
                best = best.min(cost[(i - 2) * wide + j - 2] + 0.5);
            }
            cost[i * wide + j] = best;
        }
    }
    cost[typed.len() * wide + word.len()]
}

struct Bytes<'a>(&'a [u8]);
impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        ensure!(self.0.len() >= count, "the word model is cut off");
        let (taken, rest) = self.0.split_at(count);
        self.0 = rest;
        Ok(taken)
    }
    fn int(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }
    fn varint(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            value |= u64::from(byte & 127) << shift;
            if byte & 128 == 0 {
                return Ok(value);
            }
        }
        anyhow::bail!("a number in the word model is too long")
    }
    fn text(&mut self) -> Result<String> {
        let length = u16::from_be_bytes(self.take(2)?.try_into()?);
        Ok(std::str::from_utf8(self.take(length.into())?)?.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    fn folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("android/keyboard/src/main/assets/dict")
    }
    fn english() -> &'static Words {
        static WORDS: OnceLock<Words> = OnceLock::new();
        WORDS.get_or_init(|| Words::load(&folder(), "en").unwrap())
    }
    fn arabic() -> &'static Words {
        static WORDS: OnceLock<Words> = OnceLock::new();
        WORDS.get_or_init(|| Words::load(&folder(), "ar").unwrap())
    }

    const START: Behind = (Before::Start, Before::Start);

    #[test]
    fn slips_are_corrected_and_meant_words_stay() {
        let words = english();
        for (typed, meant) in [
            ("teh", "the"),
            ("becuase", "because"),
            ("dont", "don't"),
            ("Teh", "The"),
            ("helli", "hello"),
        ] {
            assert_eq!(
                words.correct(typed, START).as_deref(),
                Some(meant),
                "{typed}"
            );
        }
        for typed in ["hello", "well", "xqzzt", "yosefh", "u2", "JavaScript", "a"] {
            assert_eq!(words.correct(typed, START), None, "{typed}");
        }
    }

    #[test]
    fn sounds_and_chat_words_stay() {
        let words = english();
        let meant =
            "lol gg afk hmm hmmm owo hehe hahaha oof yay yeet sooo nooo thx ur ofc ew shh sus btw";
        for typed in meant.split(' ') {
            assert_eq!(words.correct(typed, START), None, "{typed}");
        }
        let words = arabic();
        for typed in ["وبيته", "فالبيت", "ايش", "هههه", "شكراااا"] {
            assert_eq!(words.correct(typed, START), None, "{typed}");
        }
        assert_eq!(words.correct("لاكن", START).as_deref(), Some("لكن"));
    }

    #[test]
    fn words_are_found_without_names_and_addresses() {
        let text = "Teh 'cat', don't: see example.com, @bob, a_b or u2. End.";
        let found: Vec<&str> = words_in(text).into_iter().map(|at| &text[at]).collect();
        assert_eq!(found, ["Teh", "cat", "don't", "see", "or", "End"]);
        assert!(words_in("").is_empty() && words_in("' 12 '").is_empty());
    }

    #[test]
    fn suggestions_follow_the_words_before() {
        let words = english();
        assert_eq!(words.suggest("th", START, 3)[0], "the");
        let behind = (words.before("thank"), words.before("you"));
        assert!(words
            .next(behind, 3)
            .iter()
            .any(|word| word == "for" || word == "very"));
        let behind = (words.before("how"), words.before("are"));
        assert_eq!(words.next(behind, 3)[0], "you");
        assert!(words
            .suggest("wrld", START, 3)
            .contains(&"world".to_owned()));
        assert!(words.suggest("", START, 3).is_empty());
    }

    #[test]
    fn a_text_is_continued_at_its_end() {
        let words = english();
        assert_eq!(typing("I don't"), "don't");
        assert_eq!(typing("said 'hel"), "hel");
        assert_eq!(typing("done. "), "");
        // The word being typed, and after a space the one that usually follows.
        assert!(words.after("nice to me", 3).contains(&"meet".to_owned()));
        assert_eq!(words.after("how are ", 3)[0], "you");
        // A sentence that ended says nothing about the next one.
        assert_eq!(words.behind("how are. "), START);
        assert_eq!(words.behind(""), START);
    }

    #[test]
    fn arabic_is_found_without_its_hamza() {
        let words = arabic();
        let at = words.find(&fold("أحمد")).unwrap();
        assert_eq!(words.find(&fold("احمد")), Some(at));
        assert!(!words.suggest("السل", START, 3).is_empty());
    }

    #[test]
    fn blocked_words_are_never_offered() {
        let model = std::fs::read(folder().join("en_ngrams.bin")).unwrap();
        let blocked = format!("# a comment\n{:016x}\n", hash("hello"));
        let words = Words::new("hello\t10\nhelp\t10\n", &blocked, &model).unwrap();
        assert_eq!(words.suggest("hel", START, 3), ["help"]);
    }

    #[test]
    fn a_damaged_model_is_an_error() {
        assert!(Words::new("a\t10\n", "", b"SDNG\0\0\0\x02\0\0").is_err());
        assert!(Words::new("a\t10\n", "", b"nope").is_err());
    }
}
