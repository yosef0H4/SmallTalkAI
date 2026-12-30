//! What a model answers that writes the line again with every piece of sound, instead of only
//! adding words. It travels as text, like every answer of the speech worker.

/// No other answer starts with this.
const MARK: char = '\r';
const NEXT: char = '\u{1}';

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rewritten {
    /// The end of a long line. The model goes on with a new one, and never changes this again.
    pub done: String,
    /// The line as it is now.
    pub line: String,
    /// What will probably be said next.
    pub guess: String,
}
impl Rewritten {
    pub fn to_text(&self) -> String {
        format!("{MARK}{}{NEXT}{}{NEXT}{}", self.done, self.line, self.guess)
    }
    /// Nothing for the answer of a model that only adds words.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.strip_prefix(MARK)?.split(NEXT).map(str::to_owned);
        Some(Self {
            done: parts.next()?,
            line: parts.next()?,
            guess: parts.next()?,
        })
    }
}

/// Whether two words have the same letters, whatever their size and what is around them.
pub fn same(left: &str, right: &str) -> bool {
    let letters = |word: &str| {
        word.chars()
            .filter(|character| character.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    letters(left) == letters(right)
}
