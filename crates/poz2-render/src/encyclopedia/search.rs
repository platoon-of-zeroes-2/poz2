//! The search of the encyclopedia (issues #65 and #104): every word typed has to be in a name,
//! in any order. Umlauts and their two-letter spellings are one ("Jäger", "Jaeger", "jager"),
//! so are "IV" and "4", and a word that is in no name at all finds those it is a slip of the
//! pen away from.

/// A name as the search reads it. Folded once, when the catalog is built: the list is asked for
/// at every turn of the wheel.
pub(super) struct Name {
    plain: String,
    /// Its letters and digits with nothing between them, as written and folded.
    solid: [String; 2],
    /// Its words, folded; letters and digits stand apart ("MG42" is "mg", "42").
    words: Vec<String>,
}

/// Lower case without accents, and "ae", "oe" and "ue" as the letter they spell.
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'e' if out.ends_with(['a', 'o', 'u']) => {}
            'ä' | 'à' | 'á' | 'â' => out.push('a'),
            'ö' | 'ò' | 'ó' | 'ô' => out.push('o'),
            'ü' | 'ù' | 'ú' | 'û' => out.push('u'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ß' => out.push_str("ss"),
            c => out.push(c),
        }
    }
    out
}

fn solid(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

const ROMAN: [(&str, &str); 3] = [("iii", "3"), ("ii", "2"), ("iv", "4")];

/// The runs of letters and of digits in `text`, a Roman numeral as a number.
fn runs(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut last = None;
    for c in text.chars() {
        let kind = c.is_alphanumeric().then_some(c.is_numeric());
        match (kind, out.last_mut()) {
            (Some(_), Some(run)) if kind == last => run.push(c),
            (Some(_), _) => out.push(c.into()),
            (None, _) => {}
        }
        last = kind;
    }
    for run in &mut out {
        if let Some((_, arabic)) = ROMAN.iter().find(|(roman, _)| run == roman) {
            *run = (*arabic).into();
        }
    }
    out
}

fn is_number(run: &str) -> bool {
    run.starts_with(|c: char| c.is_numeric())
}

/// A word without the "s" of its plural.
fn singular(word: &str) -> &str {
    word.strip_suffix('s').filter(|w| w.len() >= 3 && !w.ends_with('s')).unwrap_or(word)
}

/// How many slips lead from `a` to `b`: a letter too many, missing, wrong, or two of them
/// swapped. `None` for more than `most`.
fn slips(a: &str, b: &str, most: usize) -> Option<usize> {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    let mut rows = [vec![0; b.len() + 1], (0..=b.len()).collect::<Vec<usize>>(), vec![0; b.len() + 1]];
    for i in 1..=a.len() {
        rows[2][0] = i;
        for j in 1..=b.len() {
            let wrong = usize::from(a[i - 1] != b[j - 1]);
            let mut least = (rows[1][j] + 1).min(rows[2][j - 1] + 1).min(rows[1][j - 1] + wrong);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                least = least.min(rows[0][j - 2] + 1);
            }
            rows[2][j] = least;
        }
        rows.rotate_left(1);
    }
    Some(rows[1][b.len()]).filter(|n| *n <= most)
}

/// Slips forgiven in a word: none in a short one, which is one letter away from too much.
fn forgiven(word: &str) -> usize {
    match word.chars().count() {
        _ if is_number(word) => 0,
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    }
}

/// Whether two or three letters stand for `word`: "pz" for "panzer".
fn shortens(short: &str, word: &str) -> bool {
    let mut letters = word.chars();
    (2..=3).contains(&short.chars().count())
        && !is_number(short)
        && !short.contains(['a', 'e', 'i', 'o', 'u'])
        && word.chars().next() == short.chars().next()
        && short.chars().all(|c| letters.any(|l| l == c))
}

impl Name {
    pub(super) fn of(name: &str) -> Self {
        let (plain, folded) = (name.trim().to_lowercase(), fold(name.trim()));
        Self { solid: [solid(&plain), solid(&folded)], words: runs(&folded), plain }
    }
}

/// One word of what was typed.
struct Word {
    typed: String,
    /// Its letters and digits, as typed and folded.
    solid: [String; 2],
    runs: Vec<String>,
}

impl Word {
    fn of(typed: &str) -> Self {
        // Two letters are too few to tell an umlaut from a word that begins with "ae".
        let folded = if typed.chars().count() < 3 { typed.to_string() } else { fold(typed) };
        Self { typed: typed.into(), solid: [solid(typed), solid(&folded)], runs: runs(&folded) }
    }

    /// The least that `cost` says of these `runs` over consecutive words of `name`.
    fn over(name: &Name, runs: &[String], cost: impl Fn(&str, &str, bool) -> Option<usize>) -> Option<usize> {
        let one = |words: &[String]| {
            let pairs = runs.iter().zip(words).enumerate();
            pairs.map(|(at, (run, word))| cost(run, word, at + 1 == runs.len())).sum::<Option<usize>>()
        };
        (!runs.is_empty()).then(|| name.words.windows(runs.len()).filter_map(one).min())?
    }

    /// How well `name` has the word as it is spelled: 0 for a word of its own, 1 for the
    /// beginning or the plural of one, 2 for a part of one.
    fn spelled(&self, name: &Name) -> Option<usize> {
        let whole = Self::over(name, &self.runs, |run, word, _| (run == word).then_some(0));
        let begun = || {
            Self::over(name, &self.runs, |run, word, last| {
                let starts = last && word.starts_with(run) && (!is_number(run) || run.len() > 1);
                (run == word || starts || singular(run) == singular(word)).then_some(0)
            })
        };
        let within = || {
            let [plain, folded] = &self.solid;
            name.plain.contains(&self.typed)
                || (!plain.is_empty() && name.solid[0].contains(plain))
                || (folded.chars().count() >= 3 && name.solid[1].contains(folded))
        };
        whole.or_else(|| begun().map(|_| 1)).or_else(|| within().then_some(2))
    }

    /// How far `name` is from having it, misspelled or shortened: 3 for "pz4", more for every
    /// slip.
    fn meant(&self, name: &Name) -> Option<usize> {
        let close = |run: &str, word: &str, _: bool| {
            if run == word || shortens(run, word) { Some(0) } else { slips(run, word, forgiven(run)).filter(|_| !is_number(word)) }
        };
        // "pziv": the numeral grown onto the letters.
        let glued = self.runs.last().and_then(|run| {
            let (letters, arabic) = ROMAN.iter().find_map(|(roman, arabic)| Some((run.strip_suffix(roman)?, *arabic)))?;
            let apart = [&self.runs[..self.runs.len() - 1], &[letters.to_string(), arabic.to_string()]].concat();
            (letters.len() >= 2).then_some(apart)
        });
        let glued = glued.and_then(|runs| Self::over(name, &runs, close));
        Self::over(name, &self.runs, close).into_iter().chain(glued).min().map(|slips| 3 + slips)
    }
}

/// What was typed, ready to be held against the names.
pub(super) struct Search {
    whole: String,
    folded: String,
    words: Vec<Word>,
}

impl Search {
    pub(super) fn of(typed: &str) -> Self {
        let whole = typed.trim().to_lowercase();
        // A stroke or a dot between two words asks for nothing.
        let words = whole.split_whitespace().filter(|w| w.contains(char::is_alphanumeric)).map(Word::of).collect();
        Self { folded: solid(&fold(&whole)), words, whole }
    }

    /// Where a name that has every word stands among the hits. A word that `loose` picks out is
    /// also found misspelled.
    fn place(&self, name: &Name, loose: impl Fn(usize) -> bool) -> Option<usize> {
        let mut worst = 0;
        for (at, word) in self.words.iter().enumerate() {
            worst = worst.max(word.spelled(name).or_else(|| loose(at).then(|| word.meant(name))?)?);
        }
        Some(if name.plain == self.whole {
            0
        } else if name.plain.starts_with(&self.whole) {
            1
        } else if name.solid[1].starts_with(&self.folded) {
            2
        } else {
            3 + worst
        })
    }

    /// The entries whose names have every word, the best hits first. Misspellings are looked
    /// for only where the word as it stands leads nowhere, so that a slip of the pen brings no
    /// strangers into the list of a word that is right.
    pub(super) fn find<T: Copy>(&self, names: &[(T, Name)]) -> Vec<T> {
        let known: Vec<bool> = self.words.iter().map(|w| names.iter().any(|(_, name)| w.spelled(name).is_some())).collect();
        let hits = |loose: &dyn Fn(usize) -> bool| -> Vec<(usize, T)> {
            names.iter().filter_map(|(id, name)| Some((self.place(name, loose)?, *id))).collect()
        };
        let mut found = hits(&|at| !known[at]);
        if found.is_empty() {
            found = hits(&|_| true);
        }
        found.sort_by_key(|(place, _)| *place);
        found.into_iter().map(|(_, id)| id).collect()
    }

    /// Whether `name` alone has every word as it is spelled.
    #[cfg(test)]
    pub(super) fn is_in(&self, name: &str) -> bool {
        self.place(&Name::of(name), |_| false).is_some()
    }
}
