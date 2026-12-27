//! Swipe typing: turns the path of a pointer over the letters into words.
//!
//! The Android keyboard's decoder. Points are taken at even steps along the path, each with how
//! long the pointer took there and how sharply it turned. A search walks the tree of words beside
//! the path, where letters are cheap to pass if the pointer slowed down or turned. At the end the
//! best words are measured again exactly, and the words before them have a say.
use smalltalkai::words::{keys, Behind, Words, LETTERS};
use std::sync::Arc;

/// Between two points, in keys.
const STEP: f32 = 0.25;
const AT_LETTER: f32 = 1.0 / (2.0 * 0.84 * 0.84);
/// Along the way the pointer came it is less exact.
const ALONG: f32 = AT_LETTER / 4.0;
const BETWEEN: f32 = 1.0 / (2.0 * 1.125 * 1.125);
const AT_START: f32 = 1.0 / (2.0 * 0.4 * 0.4);
const START_RADIUS: f32 = 1.6;
const STAY: f32 = 0.4;
const SKIP: f32 = 0.2625;
/// For each step short of the last letter.
const SHORT: f32 = 1.8;
const TURN: f32 = 0.5;
const WORD_WEIGHT: f32 = 0.75;
const AHEAD_WEIGHT: f32 = 0.5;
const WIDTH: f32 = 10.0;
const MOST_TOKENS: usize = 3000;
const MOST_POINTS: usize = 2048;

/// The words as a tree of keys. Words with the same keys, like "to" and "too", share a place.
pub struct Tree {
    letter: Vec<u8>,
    parent: Vec<u32>,
    /// Where the children of each place start. They end where the next ones start.
    children_from: Vec<u32>,
    children: Vec<u32>,
    words_from: Vec<u32>,
    words: Vec<u32>,
    /// How rare the commonest word from here on is.
    ahead: Vec<f32>,
}
impl Tree {
    pub fn new(words: &Words) -> Self {
        let mut entries: Vec<(Vec<u8>, u32)> = Vec::new();
        for at in 0..words.len() {
            // The first spelling stands for all.
            if at > 0 && words.folded(at) == words.folded(at - 1) {
                continue;
            }
            if let Some(keys) = keys(words.folded(at)).filter(|keys| keys.len() >= 2) {
                entries.push((keys, at as u32));
            }
        }
        entries.sort_unstable();
        // One level after another, so the children of one place lie together.
        let mut tree = Self {
            letter: vec![0],
            parent: vec![0],
            children_from: Vec::new(),
            children: Vec::new(),
            words_from: Vec::new(),
            words: Vec::with_capacity(entries.len()),
            ahead: Vec::new(),
        };
        let mut ranges = vec![(0, entries.len(), 0)];
        let mut at = 0;
        while at < ranges.len() {
            let (mut from, to, depth) = ranges[at];
            tree.words_from.push(tree.words.len() as u32);
            while from < to && entries[from].0.len() == depth {
                tree.words.push(entries[from].1);
                from += 1;
            }
            tree.children_from.push(tree.children.len() as u32);
            while from < to {
                let letter = entries[from].0[depth];
                let count = entries[from..to].partition_point(|entry| entry.0[depth] == letter);
                tree.children.push(ranges.len() as u32);
                tree.letter.push(letter);
                tree.parent.push(at as u32);
                ranges.push((from, from + count, depth + 1));
                from += count;
            }
            at += 1;
        }
        tree.words_from.push(tree.words.len() as u32);
        tree.children_from.push(tree.children.len() as u32);
        tree.ahead = vec![f32::MAX; ranges.len()];
        for at in (0..ranges.len()).rev() {
            let own = tree.words(at).iter().map(|word| words.cost(*word as usize));
            let best = own.fold(tree.ahead[at], f32::min);
            tree.ahead[at] = best;
            let parent = tree.parent[at] as usize;
            tree.ahead[parent] = tree.ahead[parent].min(best);
        }
        let best = tree.ahead[0];
        tree.ahead.iter_mut().for_each(|cost| *cost -= best);
        tree
    }
    fn words(&self, at: usize) -> &[u32] {
        &self.words[self.words_from[at] as usize..self.words_from[at + 1] as usize]
    }
    fn children(&self, at: usize) -> &[u32] {
        &self.children[self.children_from[at] as usize..self.children_from[at + 1] as usize]
    }
}

/// Where the middle of each letter's key is, in keys from the left and from the top.
pub type Places = [Option<(f32, f32)>; LETTERS];

#[derive(Clone, Copy, Default)]
struct Point {
    x: f32,
    y: f32,
    at: f32,
    took: f32,
    slow: f32,
    turn: f32,
}
#[derive(Clone, Copy)]
struct Token {
    place: u32,
    /// How far on the way from the letter before; at `steps` it is on the letter.
    step: u8,
    cost: f32,
}

/// The words of one language, ready for swiping.
pub struct Engine {
    pub words: Words,
    pub tree: Tree,
}
impl Engine {
    pub fn new(words: Words) -> Self {
        let tree = Tree::new(&words);
        Self { words, tree }
    }
}

/// One swipe, from pressing down to letting go.
pub struct Glide {
    engine: Arc<Engine>,
    letters: Places,
    points: Vec<Point>,
    /// Points the search has seen.
    searched: usize,
    last: (f32, f32, f32),
    /// Walked since the last point.
    walked: f32,
    /// How long each point took, in order.
    times: Vec<f32>,
    tokens: Vec<Token>,
    next: Vec<Token>,
    seen: std::collections::HashMap<(u32, u8), u32, Quick>,
}
/// The keys are small numbers, and there are thousands for every point.
#[derive(Default, Clone, Copy)]
struct Quick(u64);
impl std::hash::BuildHasher for Quick {
    type Hasher = Self;
    fn build_hasher(&self) -> Self {
        Self(0)
    }
}
impl std::hash::Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|byte| self.write_u32((*byte).into()));
    }
    fn write_u8(&mut self, value: u8) {
        self.write_u32(value.into());
    }
    fn write_u32(&mut self, value: u32) {
        self.0 = (self.0 ^ u64::from(value)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 ^= self.0 >> 29;
    }
}

impl Glide {
    /// Starts at a point, in keys and milliseconds.
    pub fn new(engine: Arc<Engine>, letters: Places, x: f32, y: f32) -> Self {
        let mut glide = Self {
            engine,
            letters,
            points: Vec::with_capacity(128),
            searched: 0,
            last: (x, y, 0.0),
            walked: 0.0,
            times: Vec::with_capacity(128),
            tokens: Vec::new(),
            next: Vec::new(),
            seen: Default::default(),
        };
        glide.point(x, y, 0.0);
        glide
    }

    /// `at` counts in milliseconds from the start.
    pub fn add(&mut self, x: f32, y: f32, at: f32) {
        let (mut from_x, mut from_y, mut from_at) = self.last;
        loop {
            let (dx, dy) = (x - from_x, y - from_y);
            let far = dx.hypot(dy);
            if far <= 0.0 || self.walked + far < STEP {
                self.walked += far;
                break;
            }
            let part = (STEP - self.walked) / far;
            from_x += dx * part;
            from_y += dy * part;
            from_at += (at - from_at) * part;
            self.point(from_x, from_y, from_at);
            self.walked = 0.0;
        }
        self.last = (x, y, at);
    }

    fn point(&mut self, x: f32, y: f32, at: f32) {
        if self.points.len() >= MOST_POINTS {
            return;
        }
        self.points.push(Point {
            x,
            y,
            at,
            ..Default::default()
        });
        let last = self.points.len() - 1;
        if last >= 1 {
            let i = last - 1;
            self.points[i].took = if i == 0 {
                at - self.points[0].at
            } else {
                let took = (at - self.points[i - 1].at) * 0.5;
                self.time(took);
                took
            };
        }
        if last >= 2 {
            self.finish_point(last - 2);
            self.search_to(last - 1);
        }
    }
    fn time(&mut self, took: f32) {
        let at = self.times.partition_point(|other| *other <= took);
        self.times.insert(at, took);
    }
    fn usual(&self) -> f32 {
        self.times
            .get(self.times.len() / 2)
            .map_or(1.0, |time| time.max(0.5))
    }
    fn finish_point(&mut self, i: usize) {
        let (a, b) = (i.saturating_sub(2), (i + 2).min(self.points.len() - 1));
        self.points[i].turn = if a == i || b == i {
            0.0
        } else {
            let (from, here, to) = (self.points[a], self.points[i], self.points[b]);
            let (ux, uy) = (here.x - from.x, here.y - from.y);
            let (vx, vy) = (to.x - here.x, to.y - here.y);
            let far = ux.hypot(uy) * vx.hypot(vy);
            if far < 1e-7 {
                0.0
            } else {
                ((ux * vx + uy * vy) / far).clamp(-1.0, 1.0).acos()
            }
        };
        self.points[i].slow = slowness(self.points[i].took, self.usual());
    }
    fn search_to(&mut self, end: usize) {
        while self.searched < end {
            self.search(self.searched, WIDTH, MOST_TOKENS);
            self.searched += 1;
        }
    }

    /// How many steps lead from the letter before to this one; 0 if a letter has no key.
    fn steps(&self, place: u32) -> u8 {
        let place = place as usize;
        let Some((x, y)) = self.letters[usize::from(self.engine.tree.letter[place])] else {
            return 0;
        };
        let parent = self.engine.tree.parent[place] as usize;
        if parent == 0 {
            return 1;
        }
        let Some((from_x, from_y)) = self.letters[usize::from(self.engine.tree.letter[parent])]
        else {
            return 0;
        };
        ((x - from_x).hypot(y - from_y) / STEP)
            .round()
            .clamp(1.0, 62.0) as u8
    }
    fn first_letters(&self, i: usize) -> impl Iterator<Item = Token> + '_ {
        let point = self.points[i];
        let near = START_RADIUS * START_RADIUS * AT_START;
        self.engine
            .tree
            .children(0)
            .iter()
            .filter_map(move |place| {
                let (x, y) = self.letters[usize::from(self.engine.tree.letter[*place as usize])]?;
                let cost = square(point.x - x, point.y - y) * AT_START;
                (cost <= near).then_some(Token {
                    place: *place,
                    step: 1,
                    cost,
                })
            })
    }

    fn search(&mut self, i: usize, width: f32, most: usize) {
        if i == 0 {
            self.tokens = self.first_letters(0).collect();
            return;
        }
        self.next.clear();
        self.seen.clear();
        let tokens = std::mem::take(&mut self.tokens);
        for token in &tokens {
            let steps = self.steps(token.place);
            self.offer(token.place, token.step, token.cost + STAY);
            if token.step < steps {
                self.offer(token.place, token.step + 1, token.cost);
                if token.step + 2 <= steps {
                    self.offer(token.place, token.step + 2, token.cost + SKIP);
                }
                continue;
            }
            let engine = Arc::clone(&self.engine);
            for child in engine.tree.children(token.place as usize) {
                let steps = self.steps(*child);
                if steps == 0 {
                    continue;
                }
                self.offer(*child, 1, token.cost);
                if steps >= 2 {
                    self.offer(*child, 2, token.cost + SKIP);
                }
            }
        }
        let point = self.points[i];
        let mut next = std::mem::take(&mut self.next);
        let mut best = f32::MAX;
        for token in &mut next {
            token.cost += self.misfit(token.place, token.step, &point);
            best = best.min(token.cost + self.promise(token.place));
        }
        next.retain(|token| token.cost + self.promise(token.place) <= best + width);
        if next.len() > most {
            next.select_nth_unstable_by(most, |a, b| {
                let (a, b) = (
                    a.cost + self.promise(a.place),
                    b.cost + self.promise(b.place),
                );
                a.total_cmp(&b)
            });
            next.truncate(most);
        }
        self.next = tokens;
        self.tokens = next;
    }
    fn promise(&self, place: u32) -> f32 {
        AHEAD_WEIGHT * self.engine.tree.ahead[place as usize]
    }
    fn offer(&mut self, place: u32, step: u8, cost: f32) {
        let at = *self.seen.entry((place, step)).or_insert_with(|| {
            self.next.push(Token { place, step, cost });
            self.next.len() as u32 - 1
        });
        let token = &mut self.next[at as usize];
        token.cost = token.cost.min(cost);
    }

    /// How badly a point fits a step on the way to a letter.
    fn misfit(&self, place: u32, step: u8, point: &Point) -> f32 {
        let steps = self.steps(place);
        let letter = |place: u32| {
            self.letters[usize::from(self.engine.tree.letter[place as usize])].unwrap_or_default()
        };
        let (x, y) = letter(place);
        let meant = 0.5 * (point.slow + TURN * point.turn - 1.0);
        let parent = self.engine.tree.parent[place as usize];
        if step >= steps {
            let (dx, dy) = (point.x - x, point.y - y);
            if parent == 0 {
                return square(dx, dy) * AT_LETTER - meant;
            }
            let (from_x, from_y) = letter(parent);
            let far = (x - from_x).hypot(y - from_y).max(1e-3);
            let (ux, uy) = ((x - from_x) / far, (y - from_y) / far);
            let (along, across) = (dx * ux + dy * uy, dy * ux - dx * uy);
            let turned = (point.turn / 2.5).clamp(0.0, 1.0);
            let loose = AT_LETTER + (ALONG - AT_LETTER) * turned;
            return along * along * loose + across * across * AT_LETTER - meant;
        }
        let (from_x, from_y) = letter(parent);
        let part = f32::from(step) / f32::from(steps);
        square(
            point.x - from_x - (x - from_x) * part,
            point.y - from_y - (y - from_y) * part,
        ) * BETWEEN
            + meant
    }

    /// Words the search has reached: place and cost.
    fn reached(&self) -> Vec<(u32, f32)> {
        let mut found: std::collections::HashMap<u32, f32, Quick> = Default::default();
        for token in &self.tokens {
            if self.engine.tree.words(token.place as usize).is_empty() {
                continue;
            }
            let short = self.steps(token.place).saturating_sub(token.step);
            let cost = token.cost + f32::from(short) * SHORT;
            let best = found.entry(token.place).or_insert(f32::MAX);
            *best = best.min(cost);
        }
        found.into_iter().collect()
    }
    fn ranked(&self, places: &[(u32, f32)], cost: impl Fn(usize) -> f32) -> Vec<(f32, u32, u32)> {
        let mut ranked = Vec::new();
        for (place, fits) in places {
            for word in self.engine.tree.words(*place as usize) {
                ranked.push((fits + WORD_WEIGHT * cost(*word as usize), *place, *word));
            }
        }
        ranked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        ranked
    }

    /// The best word so far, while the pointer still moves.
    pub fn preview(&self, behind: Behind) -> Option<usize> {
        let mut places = self.reached();
        places.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        places.truncate(24);
        let best = self.ranked(&places, |word| self.engine.words.cost_after(word, behind));
        best.first().map(|(_, _, word)| *word as usize)
    }

    /// The words it may be, best first.
    pub fn finish(mut self, behind: Behind, limit: usize) -> Vec<usize> {
        let count = self.points.len();
        if count < 2 {
            return Vec::new();
        }
        let rest = (self.last.2 - self.points[count - 1].at).max(0.0);
        let took = self.points[count - 1].at - self.points[count - 2].at + rest;
        self.points[count - 1].took = took;
        self.time(took);
        for i in count.saturating_sub(2)..count {
            self.finish_point(i);
        }
        self.search_to(count);
        let mut places = self.reached();
        if places.is_empty() {
            // Every word was lost on the way: look once more, further around.
            for i in 0..count {
                self.search(i, WIDTH * 3.0, MOST_TOKENS * 4);
            }
            places = self.reached();
        }
        let usual = self.usual();
        for point in &mut self.points {
            point.slow = slowness(point.took, usual);
        }
        let mut near: Vec<u32> = Vec::new();
        for (_, place, _) in self.ranked(&places, |word| self.engine.words.cost(word)) {
            if !near.contains(&place) {
                near.push(place);
            }
            if near.len() == 48 {
                break;
            }
        }
        let exact: Vec<(u32, f32)> = near
            .into_iter()
            .map(|place| (place, self.measure(place)))
            .collect();
        self.ranked(&exact, |word| self.engine.words.cost_after(word, behind))
            .into_iter()
            .take(limit)
            .map(|(_, _, word)| word as usize)
            .collect()
    }

    /// The exact cost of the whole path as this word.
    fn measure(&self, place: u32) -> f32 {
        let mut way = Vec::new();
        let mut at = place;
        while at != 0 {
            way.push(at);
            at = self.engine.tree.parent[at as usize];
        }
        let states: Vec<(u32, u8, bool)> = way
            .into_iter()
            .rev()
            .flat_map(|place| {
                let steps = self.steps(place);
                (1..=steps).map(move |step| (place, step, step == steps))
            })
            .collect();
        let far = f32::MAX / 4.0;
        let mut before = vec![far; states.len()];
        let mut now = before.clone();
        let (x, y) = self.letters[usize::from(self.engine.tree.letter[states[0].0 as usize])]
            .unwrap_or_default();
        before[0] = square(self.points[0].x - x, self.points[0].y - y) * AT_START;
        for point in &self.points[1..] {
            for (k, (place, step, _)) in states.iter().enumerate() {
                let mut best = before[k] + STAY;
                if k >= 1 {
                    best = best.min(before[k - 1]);
                }
                if k >= 2 && !states[k - 1].2 {
                    best = best.min(before[k - 2] + SKIP);
                }
                now[k] = if best >= far {
                    far
                } else {
                    best + self.misfit(*place, *step, point)
                };
            }
            std::mem::swap(&mut before, &mut now);
        }
        let last = states.len() - 1;
        let mut best = before[last];
        for (short, k) in (0..last).rev().enumerate() {
            if states[k].2 {
                break;
            }
            best = best.min(before[k] + (short + 1) as f32 * SHORT);
        }
        best
    }
}

fn square(x: f32, y: f32) -> f32 {
    x * x + y * y
}
fn slowness(took: f32, usual: f32) -> f32 {
    if took <= 0.0 {
        0.0
    } else {
        (took / usual).ln().clamp(-1.5, 2.5)
    }
}

/// The real word lists, for the tests here and those of the keyboard.
#[cfg(test)]
pub mod lists {
    use super::{Engine, Words};
    use std::sync::{Arc, OnceLock};

    fn load(language: &str) -> Arc<Engine> {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../android/keyboard/src/main/assets/dict");
        Arc::new(Engine::new(Words::load(&folder, language).unwrap()))
    }
    pub fn english() -> &'static Arc<Engine> {
        static WORDS: OnceLock<Arc<Engine>> = OnceLock::new();
        WORDS.get_or_init(|| load("en"))
    }
    pub fn arabic() -> &'static Arc<Engine> {
        static WORDS: OnceLock<Arc<Engine>> = OnceLock::new();
        WORDS.get_or_init(|| load("ar"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smalltalkai::words::{letter, Before};

    fn places(rows: &[(&str, f32)]) -> Places {
        let mut places = [None; LETTERS];
        for (row, (letters, from)) in rows.iter().enumerate() {
            for (at, c) in letters.chars().enumerate() {
                places[letter(c).unwrap()] = Some((from + at as f32 + 0.5, row as f32 + 0.5));
            }
        }
        places
    }
    /// The same shaky hand every time.
    struct Hand(u32);
    impl Hand {
        fn shake(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / (1 << 23) as f32 - 1.0
        }
    }
    fn swipe(
        engine: &Arc<Engine>,
        places: &Places,
        word: &str,
        shake: f32,
        behind: Behind,
    ) -> Vec<String> {
        let mut hand = Hand(word.bytes().map(u32::from).sum());
        let way: Vec<(f32, f32)> = keys(&smalltalkai::words::fold(word))
            .unwrap()
            .into_iter()
            .map(|slot| {
                let (x, y) = places[usize::from(slot)].unwrap();
                (x + hand.shake() * shake, y + hand.shake() * shake)
            })
            .collect();
        let mut glide = Glide::new(engine.clone(), *places, way[0].0, way[0].1);
        let mut at = 0.0;
        for pair in way.windows(2) {
            let steps =
                ((pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1) * 6.0).max(3.0) as i32;
            for step in 1..=steps {
                // Slower at both ends, as a hand moves.
                let part = step as f32 / steps as f32;
                let part = part * part * (3.0 - 2.0 * part);
                at += 11.0;
                glide.add(
                    pair[0].0 + (pair[1].0 - pair[0].0) * part + hand.shake() * 0.04,
                    pair[0].1 + (pair[1].1 - pair[0].1) * part + hand.shake() * 0.04,
                    at,
                );
            }
        }
        glide
            .finish(behind, 4)
            .into_iter()
            .map(|at| engine.words.spelled(at).to_owned())
            .collect()
    }

    #[test]
    fn a_shaky_hand_still_writes_the_words() {
        let engine = lists::english();
        let places = places(&[("qwertyuiop", 0.0), ("asdfghjkl", 0.5), ("zxcvbnm", 1.5)]);
        let text = "the quick brown fox was here and we should go back to our house because my \
                    friend will come over tonight please open that window it looks great thanks \
                    for playing with us tomorrow morning everyone wants something different";
        let (mut first, mut offered, mut count) = (0, 0, 0);
        let mut behind = (Before::Start, Before::Start);
        for word in text.split_whitespace() {
            let found = swipe(engine, &places, word, 0.3, behind);
            let same = |other: &String| other.eq_ignore_ascii_case(word);
            count += 1;
            first += usize::from(found.first().is_some_and(same));
            offered += usize::from(found.iter().any(same));
            behind = (behind.1, engine.words.before(word));
        }
        println!("{first} right and {offered} offered of {count}");
        assert!(first * 100 >= count * 88, "{first} of {count}");
        assert!(offered * 100 >= count * 95, "{offered} of {count}");
    }

    #[test]
    fn arabic_words_are_swiped_too() {
        let engine = lists::arabic();
        let places = places(&[
            ("ضصثقفغعهخحج", 0.0),
            ("شسيبلاتنمكط", 0.0),
            ("ذءؤرىةوزظد", 0.0),
        ]);
        for word in ["السلام", "عليكم", "كيف", "اليوم", "شكرا"] {
            let found = swipe(engine, &places, word, 0.2, (Before::Start, Before::Start));
            assert!(
                found
                    .iter()
                    .any(|other| smalltalkai::words::fold(other) == word),
                "{word}: {found:?}"
            );
        }
    }

    #[test]
    fn a_path_that_fits_nothing_is_no_crash() {
        let engine = lists::english();
        let empty = [None; LETTERS];
        let mut glide = Glide::new(engine.clone(), empty, 0.0, 0.0);
        for step in 0..5000 {
            glide.add(step as f32, (step % 7) as f32, step as f32);
        }
        assert!(glide.finish((Before::Start, Before::Start), 3).is_empty());
    }
}
