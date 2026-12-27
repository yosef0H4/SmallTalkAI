//! The emoji: their groups, finding one by what people call it in English and Arabic, and which
//! are used most. The lists are the Android keyboard's, and so is the way it searches
//! (`EmojiSearch.kt`, `EmojiUses.kt`).
use smalltalkai::words::{fold, is_arabic};
use std::collections::{HashMap, HashSet};

macro_rules! asset {
    ($name:literal) => {
        include_str!(concat!(
            "../../android/keyboard/src/main/assets/emoji/",
            $name
        ))
    };
}
/// The most used ones, and the groups of Unicode's list.
pub const GROUPS: usize = 10;
/// With fewer found than this, near words are tried too.
const FEW: usize = 4;
/// Words of many names that say nothing about the emoji.
const PLAIN: &str =
    "face with and the emoji symbol button sign eyes smiling grinning open mouth big \
                     hand happytears red black white blue وجه على رمز زر";
const IDEAS_EN: &str = "love laugh sad happy angry party thanks embarrassed tired scared food sick";
const IDEAS_AR: &str = "حب ضحك حزين سعيد غاضب مبروك شكرا محرج تعبان خايف اكل مريض";

/// What people say around the emoji they ask for.
const ASKING: &str = "i a an the of with want need like give show find search for me please emoji \
                      emojis one some اريد ابي ابغى عايز بدي اعطني هات ابحث عن من فضلك لو سمحت \
                      ايموجي الايموجي رمز وجه";

/// "I want the pizza emoji." asks for pizza.
pub fn asked_for(spoken: &str) -> String {
    let plain = |c: char| !c.is_alphanumeric() && c != '\'';
    let words = || {
        let words = spoken
            .split_whitespace()
            .map(|word| word.trim_matches(plain));
        words.filter(|word| !word.is_empty())
    };
    let asking = |word: &&str| ASKING.split_whitespace().any(|known| known == fold(word));
    let kept: Vec<&str> = words().filter(|word| !asking(word)).collect();
    if kept.is_empty() {
        // Nothing else was said, so that is meant.
        words().collect::<Vec<_>>().join(" ")
    } else {
        kept.join(" ")
    }
}

struct Entry {
    emoji: &'static str,
    names: Vec<&'static str>,
    others: Vec<&'static str>,
}
impl Entry {
    fn words(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.names.iter().chain(&self.others).copied()
    }
    /// How well a word of the search fits: 0 is its name, 3 only the beginning of something else.
    fn fit(&self, asked: &str) -> Option<usize> {
        let starts = |words: &[&str]| words.iter().any(|word| word.starts_with(asked));
        [
            self.names.contains(&asked),
            self.others.contains(&asked),
            starts(&self.names),
            starts(&self.others),
        ]
        .into_iter()
        .position(|fits| fits)
    }
}

pub struct Emoji {
    entries: Vec<Entry>,
    /// This many at the start are the ones most people use.
    popular: usize,
    groups: Vec<Vec<&'static str>>,
    /// Every word that finds something, with how much it finds. Popular emoji count for more.
    weights: HashMap<&'static str, usize>,
}
impl Emoji {
    pub fn new() -> Self {
        let mut lines = asset!("search.txt").lines();
        let popular = lines.next().and_then(|count| count.parse().ok());
        let entries: Vec<Entry> = lines
            .filter_map(|line| {
                let mut parts = line.split('\t');
                let mut words = || parts.next().map(|part| part.split_whitespace().collect());
                Some(Entry {
                    emoji: words().and_then(|emoji: Vec<_>| emoji.first().copied())?,
                    names: words()?,
                    others: words()?,
                })
            })
            .collect();
        let popular = popular.unwrap_or(0).min(entries.len());
        let plain: HashSet<&str> = PLAIN.split_whitespace().collect();
        let mut weights = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            for word in entry.words().filter(|word| !plain.contains(word)) {
                if word.chars().nth(1).is_some() {
                    *weights.entry(word).or_default() += if index < popular { 5 } else { 1 };
                }
            }
        }
        let known: HashSet<&str> = entries.iter().map(|entry| entry.emoji).collect();
        let mut groups: Vec<Vec<&str>> = Vec::new();
        for line in asset!("emoji.txt").lines() {
            if line.starts_with("= ") {
                groups.push(Vec::new());
            } else if let (Some(group), Some(emoji)) = (groups.last_mut(), line.split('\t').next())
            {
                // The newest ones have no names yet, and no font draws them.
                group.extend(known.get(emoji));
            }
        }
        Self {
            entries,
            popular,
            groups,
            weights,
        }
    }

    /// Every group, the most used first, which has `most` emoji.
    pub fn groups(&self, uses: &Uses, most: usize) -> Vec<Vec<&'static str>> {
        let mut groups = vec![self.most_used(uses, most)];
        groups.extend(self.groups.iter().cloned());
        groups
    }
    fn most_used(&self, uses: &Uses, limit: usize) -> Vec<&'static str> {
        let all = self.entries.iter().map(|entry| entry.emoji);
        let known: HashSet<&str> = all.clone().collect();
        let used = uses.0.iter().filter_map(|(emoji, _)| known.get(&**emoji));
        let mut seen = HashSet::new();
        let first = used.copied().chain(all);
        first
            .filter(|emoji| seen.insert(*emoji))
            .take(limit)
            .collect()
    }

    /// The best first. With nothing to look for, the most used ones.
    pub fn find(&self, query: &str, uses: &Uses, limit: usize) -> Vec<&'static str> {
        let query = fold(query);
        let asked: Vec<&str> = query.split_whitespace().collect();
        if asked.is_empty() {
            return self.most_used(uses, limit);
        }
        let mut found = self.fitting(&asked);
        if found.len() < FEW {
            // A slip, or words that no emoji has together: the nearest ones, then any of them.
            if let Some(meant) = self.mended(&asked) {
                found.extend(self.fitting(&meant));
            }
            if asked.len() > 1 {
                asked
                    .iter()
                    .for_each(|word| found.extend(self.fitting(&[word])));
            }
        }
        let mut seen = HashSet::new();
        found.retain(|index| seen.insert(*index));
        let emoji = found.iter().map(|index| self.entries[*index].emoji);
        emoji.take(limit).collect()
    }

    /// What else to look for: how the word may go on, what was likely meant, and words near to
    /// what was found.
    pub fn suggest(&self, query: &str, arabic: bool, limit: usize) -> Vec<String> {
        let folded = fold(query);
        let asked: Vec<&str> = folded.split_whitespace().collect();
        let Some((last, before)) = asked.split_last() else {
            let ideas = if arabic { IDEAS_AR } else { IDEAS_EN };
            let ideas = ideas.split_whitespace().map(str::to_owned);
            return ideas.take(limit).collect();
        };
        let with = |word: &'static str| before.iter().copied().chain([word]).collect::<Vec<_>>();
        let mut out: Vec<String> = Vec::new();
        if !query.ends_with(char::is_whitespace) {
            let longer = |word: &&str| word.len() > last.len() && word.starts_with(last);
            let mut longer: Vec<&'static str> =
                self.weights.keys().copied().filter(longer).collect();
            longer.sort_by_key(|word| (usize::MAX - self.weights[word], word.len(), *word));
            let several = if self.weights.contains_key(last) {
                2
            } else {
                4
            };
            let good = longer
                .into_iter()
                .filter(|word| before.is_empty() || !self.fitting(&with(word)).is_empty());
            out.extend(good.take(several).map(|word| with(word).join(" ")));
        }
        let mut found = self.fitting(&asked);
        if found.is_empty() {
            if let Some(meant) = self.mended(&asked) {
                found = self.fitting(&meant);
                out.push(meant.join(" "));
            }
        }
        let arabic = last.chars().next().is_some_and(is_arabic);
        let mut near: HashMap<&'static str, usize> = HashMap::new();
        for index in found.iter().take(12) {
            for word in self.entries[*index].words() {
                if self.weights.contains_key(word)
                    && word.chars().next().is_some_and(is_arabic) == arabic
                    && !asked.iter().any(|asked| word.starts_with(asked))
                {
                    *near.entry(word).or_default() += 1;
                }
            }
        }
        let mut near: Vec<_> = near.into_iter().collect();
        near.sort_by_key(|(word, count)| {
            (usize::MAX - count, usize::MAX - self.weights[word], *word)
        });
        out.extend(near.into_iter().map(|(word, _)| word.to_owned()));
        let mut seen = HashSet::new();
        out.retain(|words| seen.insert(words.clone()));
        out.truncate(limit);
        out
    }

    /// The places in `entries` for which every word fits.
    fn fitting(&self, asked: &[&str]) -> Vec<usize> {
        let arabic = |word: &str| word.chars().next().is_some_and(is_arabic);
        let mut found: Vec<(usize, usize)> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let fits = asked.iter().map(|word| entry.fit(word));
            let Some(worst) = fits
                .collect::<Option<Vec<_>>>()
                .and_then(|f| f.into_iter().max())
            else {
                continue;
            };
            let place = |word: &&str| entry.others.iter().position(|other| other == word);
            // Of two named so, the one with the shorter name is the plain one. The other words
            // stand in the order of how much they mean the emoji. Then the more used one.
            let exact = match worst {
                0 => {
                    let same = |name: &&&str| arabic(name) == arabic(asked[0]);
                    60 * entry.names.iter().filter(same).count()
                }
                1 => 15 * asked.iter().filter_map(place).max().unwrap_or(0).min(25),
                _ => 0,
            };
            let used = if index < self.popular {
                index
            } else {
                self.popular + 200
            };
            found.push((worst * 10_000 + used + exact, index));
        }
        found.sort_unstable();
        found.into_iter().map(|(_, index)| index).collect()
    }

    /// Each unknown word taken for the known one nearest to it, if there is one.
    fn mended<'a>(&self, asked: &[&'a str]) -> Option<Vec<&'a str>>
    where
        'static: 'a,
    {
        let mut changed = false;
        let mend = |word: &&'a str| {
            if self.weights.contains_key(word) || word.chars().count() < 4 {
                return *word;
            }
            let near = self.weights.iter().filter(|(known, _)| near(word, known));
            let best = near.max_by_key(|(known, weight)| (**weight, **known));
            changed |= best.is_some();
            best.map_or(*word, |(known, _)| *known)
        };
        let meant = asked.iter().map(mend).collect();
        changed.then_some(meant)
    }
}

/// One letter too many, missing or wrong, or two in the wrong order.
fn near(a: &str, b: &str) -> bool {
    if a.len().abs_diff(b.len()) > 4 {
        return false;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let same = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let (a, b) = (&a[same..], &b[same..]);
    match (a, b) {
        ([], rest) | (rest, []) => rest.len() <= 1,
        ([x, a @ ..], [y, b @ ..]) => {
            a == [&[*y], b].concat()
                || [&[*x], a].concat() == b
                || a == b
                || matches!((a, b), ([p, a @ ..], [q, b @ ..]) if x == q && y == p && a == b)
        }
    }
}

/// How much each emoji is used, the most first. Every use counts one, and what was counted before
/// fades a little with each, so a new favourite soon passes an old one.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Uses(Vec<(String, f64)>);
impl Uses {
    const FADE: f64 = 0.98;
    const KEPT: usize = 80;

    pub fn count(&mut self, emoji: &str) {
        self.0
            .iter_mut()
            .for_each(|(_, score)| *score *= Self::FADE);
        match self.0.iter_mut().find(|(known, _)| known == emoji) {
            Some((_, score)) => *score += 1.0,
            None => self.0.push((emoji.to_owned(), 1.0)),
        }
        self.0.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.0.truncate(Self::KEPT);
    }
    pub fn parse(text: &str) -> Self {
        let line = |line: &str| {
            let (emoji, score) = line.split_once('\t')?;
            let score = score.trim().parse().ok().filter(|s: &f64| s.is_finite())?;
            Some((emoji.to_owned(), score))
        };
        Self(text.lines().filter_map(line).take(Self::KEPT).collect())
    }
    pub fn save(&self) -> String {
        let line = |(emoji, score): &(String, f64)| format!("{emoji}\t{score}\n");
        self.0.iter().map(line).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(emoji: &Emoji, query: &str, limit: usize) -> Vec<&'static str> {
        emoji.find(query, &Uses::default(), limit)
    }

    /// The same questions as in the phone's `EmojiSearchTest.kt`.
    #[test]
    fn what_people_call_an_emoji_finds_it() {
        let emoji = Emoji::new();
        for (query, limit, wanted) in [
            ("fire", 12, "🔥"),
            ("Piz", 12, "🍕"),
            ("thumbs up", 12, "👍"),
            ("قلب", 12, "❤️"),
            ("بيتزا", 12, "🍕"),
            ("embarrassed", 16, "😳"),
            ("idk", 16, "🤷"),
            ("good job", 16, "👏"),
            ("lawyer", 16, "🧑‍⚖️"),
            ("مبروك", 16, "🎉"),
            ("رمضان", 16, "🌙"),
            ("happy", 4, "😊"),
            ("sad", 6, "😢"),
            // Slips.
            ("congradulations", 10, "🎉"),
            ("embarassed", 10, "😳"),
            ("pizaz", 10, "🍕"),
        ] {
            let found = find(&emoji, query, limit);
            assert!(found.contains(&wanted), "{query}: {found:?}");
        }
        // Every letter does this once, in the time of one picture.
        let begin = std::time::Instant::now();
        for query in ["p", "pi", "pizaz", "party hatt"] {
            find(&emoji, query, 120);
            emoji.suggest(query, false, 5);
        }
        let each = begin.elapsed() / 4;
        eprintln!("one search: {each:?}");
        assert!(cfg!(debug_assertions) || each.as_millis() < 30, "{each:?}");
        assert!(find(&emoji, "qqqq", 5).is_empty());
        assert_eq!(find(&emoji, " ", 5)[0], "😂");
    }

    #[test]
    fn a_spoken_wish_finds_its_emoji() {
        let emoji = Emoji::new();
        for (spoken, words, wanted) in [
            ("I want the pizza emoji.", "pizza", "🍕"),
            ("Show me a birthday cake, please.", "birthday cake", "🎂"),
            ("Thumbs up!", "Thumbs up", "👍"),
            ("أريد إيموجي قلب.", "قلب", "❤️"),
            ("Please.", "Please", "🙏"),
        ] {
            assert_eq!(asked_for(spoken), words);
            let found = find(&emoji, words, 8);
            assert!(found.contains(&wanted), "{spoken}: {found:?}");
        }
    }

    #[test]
    fn words_are_offered_to_go_on_with() {
        let emoji = Emoji::new();
        let suggest = |query, arabic| emoji.suggest(query, arabic, 6);
        assert!(suggest("", false).contains(&"sad".into()));
        assert!(suggest("", true).contains(&"حزين".into()));
        assert!(suggest("birt", false).contains(&"birthday".into()));
        assert!(suggest("sad", false).iter().all(|word| word.is_ascii()));
        for query in ["", "sad", "bir", "foo", "party h", "pizaz"] {
            for words in suggest(query, false) {
                assert!(!find(&emoji, &words, 1).is_empty(), "{query}: {words}");
            }
        }
    }

    #[test]
    fn both_keyboards_know_the_same_words() {
        let android = include_str!(concat!(
            "../../android/keyboard/src/main/kotlin/dev/shebang/devboard/dict/",
            "EmojiSearch.kt"
        ));
        for words in [PLAIN, IDEAS_EN, IDEAS_AR] {
            let words: Vec<String> = words
                .split_whitespace()
                .map(|w| format!("\"{w}\""))
                .collect();
            assert!(android.contains(&format!("Of({})", words.join(", "))));
        }
    }

    #[test]
    fn a_favourite_comes_first_and_is_remembered() {
        let emoji = Emoji::new();
        let mut uses = Uses::default();
        uses.count("🍕");
        (0..2).for_each(|_| uses.count("🦥"));
        assert_eq!(Uses::parse(&uses.save()), uses);
        let groups = emoji.groups(&uses, 52);
        assert_eq!((groups.len(), groups[0].len()), (GROUPS, 52));
        assert_eq!(groups[0][..3], ["🦥", "🍕", "😂"]);
        assert!(groups[1..].iter().flatten().count() > 1800);
        assert_eq!(Uses::parse("no score\n🍕\tNaN\n"), Uses::default());
    }
}
