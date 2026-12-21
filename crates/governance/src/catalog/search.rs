//! Searching the catalogue: what this computer found plus what the
//! project's annotations say, including annotations of assets never seen
//! here (a teammate's connection, say).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::annotations::{Annotation, Classification, Sensitivity, Term};
use super::inventory::Entry;
use super::model::AssetKind;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    /// Any of these kinds; empty: all.
    pub kinds: Vec<AssetKind>,
    /// All of these tags (ignoring case).
    pub tags: Vec<String>,
    /// Any of these classifications; empty: all.
    pub classifications: Vec<Classification>,
    /// Any of these sensitivities, on the asset or a column; empty: all.
    pub sensitivities: Vec<Sensitivity>,
    pub sensitive_only: bool,
    /// Only assets with drift not yet reviewed.
    pub drift_only: bool,
    pub hide_missing: bool,
    /// Owner, ignoring case.
    pub owner: Option<String>,
    /// A glossary term id used by the asset or a column.
    pub term: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub key: String,
    pub score: u32,
    /// Why it matched, for people: `name`, `column email`, `tag pii`…
    pub matched: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub hits: Vec<Hit>,
    /// Matches before the limit.
    pub total: usize,
}

/// One row to search: what was found here, what is said, or both.
struct Item<'a> {
    key: &'a str,
    name: &'a str,
    entry: Option<&'a Entry>,
    ann: Option<&'a Annotation>,
}

fn kind_of(item: &Item<'_>) -> Option<AssetKind> {
    item.entry.map(|e| e.asset.kind)
}

/// The name of an asset known only from its key: the last segment.
pub fn name_from_key(key: &str) -> &str {
    let rest = key.split_once(':').map_or(key, |(_, r)| r);
    rest.rsplit('/').next().unwrap_or(rest)
}

fn passes(item: &Item<'_>, f: &Filter) -> bool {
    if !f.kinds.is_empty() {
        match kind_of(item) {
            Some(k) if f.kinds.contains(&k) => {}
            _ => return false,
        }
    }
    let ann = item.ann;
    if !f.tags.is_empty() {
        // Tags of the asset or of any of its columns.
        let tags: BTreeSet<String> = ann
            .map(|a| {
                a.tags
                    .iter()
                    .chain(a.columns.values().flat_map(|c| c.tags.iter()))
                    .map(|t| t.to_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        if !f.tags.iter().all(|t| tags.contains(&t.to_lowercase())) {
            return false;
        }
    }
    if !f.classifications.is_empty() {
        match ann.and_then(|a| a.classification) {
            Some(c) if f.classifications.contains(&c) => {}
            _ => return false,
        }
    }
    if f.sensitive_only && !ann.is_some_and(Annotation::is_sensitive) {
        return false;
    }
    if !f.sensitivities.is_empty() {
        let all = ann.map(Annotation::all_sensitivities).unwrap_or_default();
        if !f.sensitivities.iter().any(|s| all.contains(s)) {
            return false;
        }
    }
    if f.drift_only && !item.entry.is_some_and(|e| e.open_drift > 0) {
        return false;
    }
    if f.hide_missing && item.entry.is_none_or(|e| e.missing_since.is_some()) {
        return false;
    }
    if let Some(o) = &f.owner
        && !ann.is_some_and(|a| a.owner.eq_ignore_ascii_case(o.trim()))
    {
        return false;
    }
    if let Some(t) = &f.term
        && !ann.is_some_and(|a| a.all_terms().contains(t.as_str()))
    {
        return false;
    }
    true
}

/// Score of one query word against one item, with what it matched.
fn score_word(
    word: &str,
    item: &Item<'_>,
    glossary: &BTreeMap<String, Term>,
) -> (u32, Vec<String>) {
    let mut score = 0;
    let mut why = Vec::new();
    let name = item.name.to_lowercase();
    if name == word {
        score += 100;
        why.push("name".to_string());
    } else if name.starts_with(word) {
        score += 60;
        why.push("name".to_string());
    } else if name.contains(word) {
        score += 40;
        why.push("name".to_string());
    }
    if let Some(e) = item.entry {
        let mut col_hit = None;
        for c in &e.asset.columns {
            let n = c.name.to_lowercase();
            let s = if n == word {
                30
            } else if n.contains(word) {
                20
            } else if c.description.to_lowercase().contains(word) {
                6
            } else {
                0
            };
            if s > col_hit.map_or(0, |(x, _)| x) {
                col_hit = Some((s, c.name.as_str()));
            }
        }
        if let Some((s, c)) = col_hit {
            score += s;
            why.push(format!("column {c}"));
        }
        if e.asset.description.to_lowercase().contains(word) {
            score += 8;
            why.push("source description".into());
        }
        if e.asset.location.to_lowercase().contains(word)
            || e.asset.detail.to_lowercase().contains(word)
        {
            score += 5;
            why.push("location".into());
        }
    } else if item.key.to_lowercase().contains(word) {
        score += 5;
        why.push("location".into());
    }
    if let Some(a) = item.ann {
        if let Some(t) = a.tags.iter().find(|t| t.to_lowercase() == word) {
            score += 30;
            why.push(format!("tag {t}"));
        } else if let Some(t) = a.tags.iter().find(|t| t.to_lowercase().contains(word)) {
            score += 15;
            why.push(format!("tag {t}"));
        }
        if a.description.to_lowercase().contains(word) {
            score += 10;
            why.push("description".into());
        }
        if a.owner.to_lowercase().contains(word) {
            score += 10;
            why.push("owner".into());
        }
        if let Some(c) = a.classification
            && c.token() == word
        {
            score += 10;
            why.push(format!("classified {}", c.token()));
        }
        if let Some(s) = a
            .all_sensitivities()
            .into_iter()
            .find(|s| s.token() == word)
        {
            score += 10;
            why.push(format!("sensitive: {}", s.token()));
        }
        for (col, ca) in &a.columns {
            if ca.description.to_lowercase().contains(word)
                || ca.tags.iter().any(|t| t.to_lowercase().contains(word))
            {
                score += 8;
                why.push(format!("column {col}"));
                break;
            }
        }
        for id in a.all_terms() {
            if let Some(t) = glossary.get(id) {
                let hit = t.name.to_lowercase().contains(word)
                    || t.synonyms.iter().any(|s| s.to_lowercase().contains(word));
                if hit {
                    score += 25;
                    why.push(format!("term {}", t.name));
                    break;
                }
            }
        }
    }
    (score, why)
}

/// Searches `entries` (found here) and `annotations` (said in the
/// project). Every word of `query` must match something (name, columns,
/// description, tags, owner, classification, sensitivity, glossary terms
/// and their synonyms, location). An empty query lists everything that
/// passes the filter, by name.
pub fn search(
    entries: &[Entry],
    annotations: &BTreeMap<String, Annotation>,
    glossary: &BTreeMap<String, Term>,
    query: &str,
    filter: &Filter,
    limit: usize,
) -> SearchResult {
    let mut items: Vec<Item<'_>> = entries
        .iter()
        .map(|e| Item {
            key: &e.asset.key,
            name: &e.asset.name,
            entry: Some(e),
            ann: annotations.get(&e.asset.key),
        })
        .collect();
    let known: BTreeSet<&str> = entries.iter().map(|e| e.asset.key.as_str()).collect();
    for (k, a) in annotations {
        if !known.contains(k.as_str()) {
            items.push(Item {
                key: k,
                name: name_from_key(k),
                entry: None,
                ann: Some(a),
            });
        }
    }
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut hits: Vec<(Hit, String)> = Vec::new();
    'items: for item in &items {
        if !passes(item, filter) {
            continue;
        }
        let mut total = 0;
        let mut why: Vec<String> = Vec::new();
        for w in &words {
            let (s, mut reasons) = score_word(w, item, glossary);
            if s == 0 {
                continue 'items;
            }
            total += s;
            reasons.retain(|r| !why.contains(r));
            why.extend(reasons);
        }
        hits.push((
            Hit {
                key: item.key.to_string(),
                score: total,
                matched: why,
            },
            item.name.to_lowercase(),
        ));
    }
    hits.sort_by(|(a, an), (b, bn)| {
        b.score
            .cmp(&a.score)
            .then_with(|| an.cmp(bn))
            .then_with(|| a.key.cmp(&b.key))
    });
    let total = hits.len();
    SearchResult {
        hits: hits.into_iter().take(limit).map(|(h, _)| h).collect(),
        total,
    }
}

/// Tags and owners in use, with how many assets use them, for filters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facets {
    pub tags: Vec<(String, u32)>,
    pub owners: Vec<(String, u32)>,
}

pub fn facets(annotations: &BTreeMap<String, Annotation>) -> Facets {
    let mut tags: BTreeMap<String, (String, u32)> = BTreeMap::new();
    let mut owners: BTreeMap<String, (String, u32)> = BTreeMap::new();
    for a in annotations.values() {
        let mut seen = BTreeSet::new();
        for t in a
            .tags
            .iter()
            .chain(a.columns.values().flat_map(|c| c.tags.iter()))
        {
            if seen.insert(t.to_lowercase()) {
                tags.entry(t.to_lowercase()).or_insert((t.clone(), 0)).1 += 1;
            }
        }
        if !a.owner.is_empty() {
            owners
                .entry(a.owner.to_lowercase())
                .or_insert((a.owner.clone(), 0))
                .1 += 1;
        }
    }
    Facets {
        tags: tags.into_values().collect(),
        owners: owners.into_values().collect(),
    }
}
