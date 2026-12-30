//! What a map is called where only its file's name travels: a draft, a match of the server
//! list, a seat to go back to.

use poz2_map::MapCatalogEntry;

/// The name of the map with the file `stem`: the map's own, in the player's language, as every
/// list of the lobby shows it. A map that is not installed here is called by its file.
pub(crate) fn map_name(catalog: &[MapCatalogEntry], stem: &str) -> String {
    let own = entry_of(catalog, stem).map(|entry| entry.display_name.trim()).filter(|name| !name.is_empty());
    own.map_or_else(|| map_stem_title(stem), str::to_string)
}

/// The installed map with the file `stem`.
pub(crate) fn entry_of<'a>(catalog: &'a [MapCatalogEntry], stem: &str) -> Option<&'a MapCatalogEntry> {
    catalog.iter().find(|entry| {
        let path = &entry.scenario_path;
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        file.strip_suffix(".sgb").unwrap_or(file).eq_ignore_ascii_case(stem)
    })
}

/// `2p_langres` / `langres` -> `Langres`.
pub(crate) fn map_stem_title(stem: &str) -> String {
    match stem {
        "crossroadswx" => return "Crossroads Winter".to_string(),
        "highwaybaku" => return "Highway to Baku".to_string(),
        "roadtoarnhem" => return "Road to Arnhem".to_string(),
        "aod" => return "Alliance of Defiance".to_string(),
        _ => {}
    }
    let after_digits = stem.trim_start_matches(|c: char| c.is_ascii_digit());
    let core = if after_digits.len() < stem.len() {
        after_digits
            .strip_prefix(['p', 'P'])
            .unwrap_or(after_digits)
            .trim_start_matches(['_', '-'])
    } else {
        stem
    };
    // Every retail map of the last years carries the game's name.
    let core = core.strip_prefix("coh2_").unwrap_or(core);
    let core = if core.is_empty() { stem } else { core };
    let mut words: Vec<&str> = core.split('_').filter(|w| !w.is_empty()).collect();
    if let Some((the, rest)) = words.first().and_then(|first| after_article(first)) {
        words.splice(..1, [the, rest]);
    }
    words
        .into_iter()
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whole words that only begin like an article.
const NOT_AN_ARTICLE: [&str; 19] = [
    "theban", "thebes", "theft", "their", "theirs", "theme", "themes", "themis", "thence", "there", "thereby",
    "therefore", "thereof", "these", "thesis", "theta", "thetis", "thebans", "thefts",
];
/// Beginnings of such words, each long enough that no name after an article shares it: `theodor`
/// and not `theod`, which `the oder` has too.
const NOT_AN_ARTICLE_YET: [&str; 17] = [
    "theater", "theatr", "theodor", "theolog", "theorem", "theoret", "theory", "theorie", "therapy", "therapist", "therapeut",
    "theresa", "theresien", "therm", "thesaur", "thespian", "thessal",
];

/// `thesteppes` as `the` and `steppes`: file names often run the article and the name together.
/// `None` for a word that is no such pair (`theatre`, `thermal`).
fn after_article(word: &str) -> Option<(&str, &str)> {
    let lower = word.to_ascii_lowercase();
    // data-driven-ok: the file name of a map, not a blueprint
    let (the, rest) = lower.starts_with("the").then(|| word.split_at(3))?;
    // data-driven-ok: the same map file name
    let whole = NOT_AN_ARTICLE.contains(&lower.as_str()) || NOT_AN_ARTICLE_YET.iter().any(|w| lower.starts_with(w));
    // Shorter ones are words of their own: `them`, `then`, `they`.
    (!whole && rest.chars().count() >= 3).then_some((the, rest))
}

#[cfg(test)]
#[path = "map_names_tests.rs"]
mod tests;
