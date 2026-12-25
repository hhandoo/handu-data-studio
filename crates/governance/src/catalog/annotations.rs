//! What people say about assets: descriptions, owners, tags,
//! classifications, sensitive-data flags, retention and glossary terms.
//!
//! Kept in the project under `catalog/`, as pretty JSON with sorted keys,
//! so it goes into version control with the project and merges line by
//! line:
//!
//! - `catalog/assets.json`: annotations by asset key;
//! - `catalog/glossary.json`: glossary terms by id.
//!
//! Every change re-reads the file under a lock (`history/catalog.lock`, an
//! OS file lock), changes one entry and writes the file atomically. Two
//! windows editing different assets therefore keep both edits; for the
//! same asset the later save wins. Fields this version does not know are
//! kept as they were.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::keys;
use crate::error::{GovernanceError, GovernanceResult};

pub const CATALOG_DIR: &str = "catalog";
const ASSETS_FILE: &str = "assets.json";
const GLOSSARY_FILE: &str = "glossary.json";
const ASSETS_FORMAT: &str = "handuforge-catalog";
const GLOSSARY_FORMAT: &str = "handuforge-glossary";

/// The format tags written before the rename to handuFORGE (ADR-0057). Such
/// files are read as before, and keep their tag when saved (a file is written
/// back with the tag it was read with), so the versions released before the
/// rename can still read a project shared with them. New files get the new tag.
const LEGACY_PREFIX: &str = "handu-data-studio-";
const PREFIX: &str = "handuforge-";
pub const FILE_VERSION: u32 = 1;
/// Larger catalogue and quality files are refused rather than read into
/// memory.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

const MAX_DESCRIPTION: usize = 4000;
const MAX_SHORT: usize = 200;
const MAX_TAGS: usize = 32;
const MAX_TAG: usize = 40;
const MAX_SYNONYMS: usize = 20;

/// How widely an asset may be shared. Ordered from least to most
/// restricted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    Public,
    Internal,
    Confidential,
    Restricted,
}

impl Classification {
    pub fn token(self) -> &'static str {
        match self {
            Classification::Public => "public",
            Classification::Internal => "internal",
            Classification::Confidential => "confidential",
            Classification::Restricted => "restricted",
        }
    }

    pub fn from_token(t: &str) -> Option<Self> {
        [
            Classification::Public,
            Classification::Internal,
            Classification::Confidential,
            Classification::Restricted,
        ]
        .into_iter()
        .find(|c| c.token() == t)
    }
}

/// Kinds of sensitive data an asset or column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    /// Identifies a person: names, birth dates, national ids.
    Personal,
    /// Reaches a person: email, phone, postal address.
    Contact,
    /// Accounts, cards, salaries.
    Financial,
    Health,
    /// Passwords, tokens, keys kept as data.
    Secret,
    Other,
}

pub const ALL_SENSITIVITIES: [Sensitivity; 6] = [
    Sensitivity::Personal,
    Sensitivity::Contact,
    Sensitivity::Financial,
    Sensitivity::Health,
    Sensitivity::Secret,
    Sensitivity::Other,
];

impl Sensitivity {
    pub fn token(self) -> &'static str {
        match self {
            Sensitivity::Personal => "personal",
            Sensitivity::Contact => "contact",
            Sensitivity::Financial => "financial",
            Sensitivity::Health => "health",
            Sensitivity::Secret => "secret",
            Sensitivity::Other => "other",
        }
    }

    pub fn from_token(t: &str) -> Option<Self> {
        ALL_SENSITIVITIES.into_iter().find(|s| s.token() == t)
    }
}

/// How long data should be kept, as declared. The app never deletes data
/// because of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Retention {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnAnnotation {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sensitivity: Vec<Sensitivity>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ColumnAnnotation {
    pub fn is_empty(&self) -> bool {
        self.description.is_empty()
            && self.sensitivity.is_empty()
            && self.tags.is_empty()
            && self.terms.is_empty()
            && self.extra.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Annotation {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classification: Option<Classification>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sensitivity: Vec<Sensitivity>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub columns: BTreeMap<String, ColumnAnnotation>,
    /// Lineage people declare (ADR-0030): keys of assets this one comes
    /// from, where nothing the app can read says so (a notebook's inputs,
    /// a table an outside tool fills).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub upstream: Vec<String>,
    /// Keys of assets this one feeds.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub downstream: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub updated_at: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Annotation {
    /// Nothing said about the asset (ignoring when that was).
    pub fn is_empty(&self) -> bool {
        self.description.is_empty()
            && self.owner.is_empty()
            && self.classification.is_none()
            && self.tags.is_empty()
            && self.sensitivity.is_empty()
            && self.terms.is_empty()
            && self.retention.is_none()
            && self.columns.is_empty()
            && self.upstream.is_empty()
            && self.downstream.is_empty()
            && self.extra.is_empty()
    }

    /// The asset or one of its columns is flagged as sensitive.
    pub fn is_sensitive(&self) -> bool {
        !self.sensitivity.is_empty() || self.columns.values().any(|c| !c.sensitivity.is_empty())
    }

    /// Every sensitivity of the asset and its columns.
    pub fn all_sensitivities(&self) -> BTreeSet<Sensitivity> {
        self.sensitivity
            .iter()
            .chain(self.columns.values().flat_map(|c| c.sensitivity.iter()))
            .copied()
            .collect()
    }

    /// Every glossary term used by the asset or its columns.
    pub fn all_terms(&self) -> BTreeSet<&str> {
        self.terms
            .iter()
            .chain(self.columns.values().flat_map(|c| c.terms.iter()))
            .map(String::as_str)
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Term {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub synonyms: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub updated_at: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct AssetsFile {
    format: String,
    version: u32,
    #[serde(default)]
    assets: BTreeMap<String, Annotation>,
}

#[derive(Debug, Serialize, Deserialize)]
struct GlossaryFile {
    format: String,
    version: u32,
    #[serde(default)]
    terms: BTreeMap<String, Term>,
}

pub(crate) fn stamp(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) fn clean_text(
    field: &str,
    text: &str,
    max: usize,
    multiline: bool,
) -> GovernanceResult<String> {
    // Windows line ends become plain ones before anything is checked.
    let t = if multiline {
        text.trim().replace("\r\n", "\n")
    } else {
        text.trim().to_string()
    };
    if t.chars().count() > max {
        return Err(GovernanceError::Invalid(format!(
            "the {field} is longer than {max} characters"
        )));
    }
    let bad = t
        .chars()
        .any(|c| c.is_control() && !(multiline && (c == '\n' || c == '\t')));
    if bad {
        return Err(GovernanceError::Invalid(format!(
            "the {field} contains control characters"
        )));
    }
    Ok(t)
}

/// Trims tags, drops empty ones and repeats (ignoring case, first spelling
/// kept), sorts them, and refuses odd characters.
fn clean_tags(tags: &[String]) -> GovernanceResult<Vec<String>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for t in tags {
        let t = t.trim();
        if t.is_empty() {
            continue;
        }
        let ok = t.chars().count() <= MAX_TAG
            && t.chars()
                .all(|c| c.is_alphanumeric() || " -_.:".contains(c));
        if !ok {
            return Err(GovernanceError::Invalid(format!(
                "{t:?} is not a valid tag: use up to {MAX_TAG} letters, digits, spaces, '-', '_', '.' or ':'"
            )));
        }
        if seen.insert(t.to_lowercase()) {
            out.push(t.to_string());
        }
    }
    if out.len() > MAX_TAGS {
        return Err(GovernanceError::Invalid(format!(
            "at most {MAX_TAGS} tags per asset or column"
        )));
    }
    out.sort_by_key(|t| t.to_lowercase());
    Ok(out)
}

fn clean_sens(s: &[Sensitivity]) -> Vec<Sensitivity> {
    let set: BTreeSet<Sensitivity> = s.iter().copied().collect();
    set.into_iter().collect()
}

fn clean_terms(
    terms: &[String],
    glossary: &BTreeMap<String, Term>,
) -> GovernanceResult<Vec<String>> {
    let mut set = BTreeSet::new();
    for t in terms {
        if !glossary.contains_key(t) {
            return Err(GovernanceError::Invalid(format!(
                "the glossary has no term {t:?}"
            )));
        }
        set.insert(t.clone());
    }
    Ok(set.into_iter().collect())
}

/// Validates and tidies an annotation before it is saved.
fn normalise(ann: &Annotation, glossary: &BTreeMap<String, Term>) -> GovernanceResult<Annotation> {
    let retention = match &ann.retention {
        None => None,
        Some(r) => {
            if let Some(d) = r.days
                && !(1..=36_500).contains(&d)
            {
                return Err(GovernanceError::Invalid(
                    "a retention period is 1 to 36,500 days".into(),
                ));
            }
            let note = clean_text("retention note", &r.note, MAX_SHORT, false)?;
            (r.days.is_some() || !note.is_empty()).then_some(Retention { days: r.days, note })
        }
    };
    let mut columns = BTreeMap::new();
    for (name, c) in &ann.columns {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 256 || name.chars().any(char::is_control) {
            return Err(GovernanceError::Invalid(format!(
                "{name:?} is not a column name"
            )));
        }
        let c = ColumnAnnotation {
            description: clean_text("column description", &c.description, MAX_DESCRIPTION, true)?,
            sensitivity: clean_sens(&c.sensitivity),
            tags: clean_tags(&c.tags)?,
            terms: clean_terms(&c.terms, glossary)?,
            extra: c.extra.clone(),
        };
        if !c.is_empty() {
            columns.insert(name.to_string(), c);
        }
    }
    Ok(Annotation {
        description: clean_text("description", &ann.description, MAX_DESCRIPTION, true)?,
        owner: clean_text("owner", &ann.owner, MAX_SHORT, false)?,
        classification: ann.classification,
        tags: clean_tags(&ann.tags)?,
        sensitivity: clean_sens(&ann.sensitivity),
        terms: clean_terms(&ann.terms, glossary)?,
        retention,
        columns,
        upstream: clean_links("comes from", &ann.upstream)?,
        downstream: clean_links("feeds", &ann.downstream)?,
        updated_at: ann.updated_at.clone(),
        extra: ann.extra.clone(),
    })
}

/// At most this many declared links each way.
pub const MAX_LINKS: usize = 50;

fn clean_links(what: &str, links: &[String]) -> GovernanceResult<Vec<String>> {
    let set: BTreeSet<String> = links
        .iter()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();
    if set.len() > MAX_LINKS {
        return Err(GovernanceError::Invalid(format!(
            "at most {MAX_LINKS} assets in \"{what}\""
        )));
    }
    for k in &set {
        keys::check(k).map_err(GovernanceError::Invalid)?;
    }
    Ok(set.into_iter().collect())
}

/// A term id from its name: lower-case letters and digits joined by `-`.
pub fn term_id(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out.chars().take(60).collect()
}

/// The catalogue files of one project.
#[derive(Debug, Clone)]
pub struct CatalogFiles {
    root: PathBuf,
}

impl CatalogFiles {
    /// `project_root` is the `.hdw` folder.
    pub fn new(project_root: impl Into<PathBuf>) -> Self {
        Self {
            root: project_root.into(),
        }
    }

    pub fn dir(&self) -> PathBuf {
        self.root.join(CATALOG_DIR)
    }

    /// The project folder the catalogue files are checked against.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    fn assets_path(&self) -> PathBuf {
        self.dir().join(ASSETS_FILE)
    }

    fn glossary_path(&self) -> PathBuf {
        self.dir().join(GLOSSARY_FILE)
    }

    /// Holds the catalogue lock until dropped.
    pub(crate) fn lock(&self) -> GovernanceResult<File> {
        let dir = self.root.join("history");
        // A linked history/ or lock file from a shared project is not
        // followed out of the project.
        hds_core::fs_guard::create_dir_all_within(&self.root, &dir)
            .map_err(|e| GovernanceError::io(&dir, e))?;
        let path = dir.join("catalog.lock");
        hds_core::fs_guard::check_within(&self.root, &path)
            .map_err(|e| GovernanceError::io(&path, e))?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| GovernanceError::io(&path, e))?;
        file.lock().map_err(|e| GovernanceError::io(&path, e))?;
        Ok(file)
    }

    fn read_assets(&self) -> GovernanceResult<AssetsFile> {
        let path = self.assets_path();
        let file: Option<AssetsFile> = read_file(&path)?;
        let file = file.unwrap_or(AssetsFile {
            format: ASSETS_FORMAT.into(),
            version: FILE_VERSION,
            assets: BTreeMap::new(),
        });
        check_header(&path, &file.format, ASSETS_FORMAT, file.version)?;
        Ok(file)
    }

    fn read_glossary(&self) -> GovernanceResult<GlossaryFile> {
        let path = self.glossary_path();
        let file: Option<GlossaryFile> = read_file(&path)?;
        let file = file.unwrap_or(GlossaryFile {
            format: GLOSSARY_FORMAT.into(),
            version: FILE_VERSION,
            terms: BTreeMap::new(),
        });
        check_header(&path, &file.format, GLOSSARY_FORMAT, file.version)?;
        Ok(file)
    }

    pub fn annotations(&self) -> GovernanceResult<BTreeMap<String, Annotation>> {
        Ok(self.read_assets()?.assets)
    }

    pub fn annotation(&self, key: &str) -> GovernanceResult<Option<Annotation>> {
        Ok(self.read_assets()?.assets.remove(key))
    }

    pub fn glossary(&self) -> GovernanceResult<BTreeMap<String, Term>> {
        Ok(self.read_glossary()?.terms)
    }

    /// Saves what is said about `key`, replacing what was said before. An
    /// empty annotation removes the entry. Returns the annotation as
    /// stored (tidied, with its time).
    pub fn save_annotation(
        &self,
        key: &str,
        ann: &Annotation,
        now: DateTime<Utc>,
    ) -> GovernanceResult<Option<Annotation>> {
        self.update(key, now, |_| ann.clone())
    }

    /// Re-reads the file under the lock, replaces `key`'s annotation with
    /// `change(current)`, validated, and writes the file.
    fn update(
        &self,
        key: &str,
        now: DateTime<Utc>,
        change: impl FnOnce(Annotation) -> Annotation,
    ) -> GovernanceResult<Option<Annotation>> {
        keys::check(key).map_err(GovernanceError::Invalid)?;
        let _lock = self.lock()?;
        let glossary = self.read_glossary()?.terms;
        let mut file = self.read_assets()?;
        let current = file.assets.get(key).cloned().unwrap_or_default();
        let mut clean = normalise(&change(current), &glossary)?;
        if clean
            .upstream
            .iter()
            .chain(&clean.downstream)
            .any(|k| k == key)
        {
            return Err(GovernanceError::Invalid(
                "an asset cannot come from or feed itself".into(),
            ));
        }
        let stored = if clean.is_empty() {
            file.assets.remove(key);
            None
        } else {
            clean.updated_at = stamp(now);
            file.assets.insert(key.to_string(), clean.clone());
            Some(clean)
        };
        file.version = FILE_VERSION;
        write_atomic(&self.root, &self.assets_path(), &file)?;
        Ok(stored)
    }

    /// Sets the lineage people declare for `key`, keeping the rest of what
    /// is said about it.
    pub fn save_lineage(
        &self,
        key: &str,
        upstream: &[String],
        downstream: &[String],
        now: DateTime<Utc>,
    ) -> GovernanceResult<Option<Annotation>> {
        self.update(key, now, |mut ann| {
            ann.upstream = upstream.to_vec();
            ann.downstream = downstream.to_vec();
            ann
        })
    }

    /// Moves what is said about `from` to `to` (an asset renamed at its
    /// source). Refused if `to` already has annotations.
    pub fn move_annotation(&self, from: &str, to: &str) -> GovernanceResult<()> {
        keys::check(to).map_err(GovernanceError::Invalid)?;
        let _lock = self.lock()?;
        let mut file = self.read_assets()?;
        if file.assets.contains_key(to) {
            return Err(GovernanceError::Invalid(format!(
                "{to} already has a description or tags; edit it instead"
            )));
        }
        let Some(ann) = file.assets.remove(from) else {
            return Err(GovernanceError::Invalid(format!(
                "nothing is recorded about {from}"
            )));
        };
        file.assets.insert(to.to_string(), ann);
        write_atomic(&self.root, &self.assets_path(), &file)
    }

    /// Adds a term (`id` `None`: the id comes from the name) or changes
    /// one. Returns its id and the term as stored.
    pub fn save_term(
        &self,
        id: Option<&str>,
        term: &Term,
        now: DateTime<Utc>,
    ) -> GovernanceResult<(String, Term)> {
        let _lock = self.lock()?;
        let mut file = self.read_glossary()?;
        let name = clean_text("term name", &term.name, 100, false)?;
        if name.is_empty() {
            return Err(GovernanceError::Invalid("a term needs a name".into()));
        }
        let mut synonyms = Vec::new();
        let mut seen = BTreeSet::new();
        for s in &term.synonyms {
            let s = clean_text("synonym", s, 100, false)?;
            if !s.is_empty() && seen.insert(s.to_lowercase()) {
                synonyms.push(s);
            }
        }
        if synonyms.len() > MAX_SYNONYMS {
            return Err(GovernanceError::Invalid(format!(
                "at most {MAX_SYNONYMS} synonyms per term"
            )));
        }
        let id = match id {
            Some(id) => {
                if !file.terms.contains_key(id) {
                    return Err(GovernanceError::Invalid(format!(
                        "the glossary has no term {id:?}"
                    )));
                }
                id.to_string()
            }
            None => {
                let base = term_id(&name);
                if base.is_empty() {
                    return Err(GovernanceError::Invalid(
                        "a term name needs at least one letter or digit".into(),
                    ));
                }
                let mut id = base.clone();
                let mut n = 2;
                while file.terms.contains_key(&id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                id
            }
        };
        let lower = name.to_lowercase();
        if let Some((other, _)) = file
            .terms
            .iter()
            .find(|(k, t)| **k != id && t.name.to_lowercase() == lower)
        {
            return Err(GovernanceError::Invalid(format!(
                "the glossary already has a term named {name:?} ({other})"
            )));
        }
        let stored = Term {
            name,
            definition: clean_text("definition", &term.definition, MAX_DESCRIPTION, true)?,
            synonyms,
            owner: clean_text("owner", &term.owner, MAX_SHORT, false)?,
            updated_at: stamp(now),
            extra: term.extra.clone(),
        };
        file.terms.insert(id.clone(), stored.clone());
        file.version = FILE_VERSION;
        write_atomic(&self.root, &self.glossary_path(), &file)?;
        Ok((id, stored))
    }

    /// Removes a term no asset uses.
    pub fn delete_term(&self, id: &str) -> GovernanceResult<()> {
        let _lock = self.lock()?;
        let assets = self.read_assets()?.assets;
        let mut file = self.read_glossary()?;
        let Some(term) = file.terms.get(id) else {
            return Err(GovernanceError::Invalid(format!(
                "the glossary has no term {id:?}"
            )));
        };
        let users: Vec<String> = assets
            .iter()
            .filter(|(_, a)| a.all_terms().contains(id))
            .map(|(k, _)| k.clone())
            .collect();
        if !users.is_empty() {
            return Err(GovernanceError::TermInUse {
                term: term.name.clone(),
                assets: users,
            });
        }
        file.terms.remove(id);
        write_atomic(&self.root, &self.glossary_path(), &file)
    }
}

/// Only a regular file is read, and at most [`MAX_FILE_BYTES`] of it: a
/// link to a device or a pipe in a shared project is refused (F45).
pub(crate) fn read_file<T: DeserializeOwned>(path: &Path) -> GovernanceResult<Option<T>> {
    let bytes = match hds_core::fs_guard::read_regular_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(b)) => b,
        Ok(None) => {
            return Err(GovernanceError::Format {
                file: display_name(path),
                message: format!(
                    "the file is larger than {} MB",
                    MAX_FILE_BYTES / 1024 / 1024
                ),
            });
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(GovernanceError::io(path, e)),
    };
    let text = String::from_utf8(bytes).map_err(|_| GovernanceError::Format {
        file: display_name(path),
        message: "the file is not UTF-8 text".into(),
    })?;
    // Read the header first, so a newer file is reported as newer rather
    // than as broken.
    let header: Value = serde_json::from_str(&text).map_err(|e| GovernanceError::Format {
        file: display_name(path),
        message: e.to_string(),
    })?;
    if let Some(v) = header.get("version").and_then(Value::as_u64)
        && v > u64::from(FILE_VERSION)
    {
        return Err(GovernanceError::NewerFormat {
            file: display_name(path),
            found: u32::try_from(v).unwrap_or(u32::MAX),
            supported: FILE_VERSION,
        });
    }
    serde_json::from_value(header)
        .map(Some)
        .map_err(|e| GovernanceError::Format {
            file: display_name(path),
            message: e.to_string(),
        })
}

fn display_name(path: &Path) -> String {
    format!(
        "{CATALOG_DIR}/{}",
        path.file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default()
    )
}

pub(crate) fn check_header(
    path: &Path,
    format: &str,
    want: &str,
    version: u32,
) -> GovernanceResult<()> {
    if format != want && format != want.replacen(PREFIX, LEGACY_PREFIX, 1) {
        return Err(GovernanceError::Format {
            file: display_name(path),
            message: format!("expected format {want:?}, found {format:?}"),
        });
    }
    if version > FILE_VERSION {
        return Err(GovernanceError::NewerFormat {
            file: display_name(path),
            found: version,
            supported: FILE_VERSION,
        });
    }
    Ok(())
}

/// A crash leaves either the old file or the new one, never a partial one.
/// The folders from the project `root` down to `path` are created and
/// checked without following links, so a linked `catalog/` from a shared
/// project is refused rather than written through.
pub(crate) fn write_atomic<T: Serialize>(
    root: &Path,
    path: &Path,
    value: &T,
) -> GovernanceResult<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    hds_core::fs_guard::create_dir_all_within(root, dir)
        .map_err(|e| GovernanceError::io(dir, e))?;
    hds_core::fs_guard::check_within(root, path).map_err(|e| GovernanceError::io(path, e))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| GovernanceError::io(dir, e))?;
    serde_json::to_writer_pretty(&mut tmp, value).map_err(|e| GovernanceError::Format {
        file: display_name(path),
        message: e.to_string(),
    })?;
    tmp.write_all(b"\n")
        .map_err(|e| GovernanceError::io(path, e))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| GovernanceError::io(path, e))?;
    tmp.persist(path)
        .map_err(|e| GovernanceError::io(path, e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::fs;

    #[cfg(unix)]
    fn returns_in_time<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("the read blocked instead of refusing a non-regular file")
    }

    #[cfg(unix)]
    fn mkfifo(path: &Path) {
        let ok = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .expect("mkfifo");
        assert!(ok.success());
    }

    /// F45: catalogue and quality files that are pipes or links to a device
    /// are refused, not read without end.
    #[cfg(unix)]
    #[test]
    fn catalogue_files_that_are_not_regular_files_are_refused() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join(CATALOG_DIR)).expect("mkdir");
        mkfifo(&root.join(CATALOG_DIR).join(GLOSSARY_FILE));
        mkfifo(&root.join(CATALOG_DIR).join("quality.json"));
        let r = root.clone();
        assert!(returns_in_time(move || CatalogFiles::new(r)
            .glossary()
            .is_err()));
        let r = root.clone();
        assert!(returns_in_time(move || {
            crate::quality::QualityFiles::new(r).rules().is_err()
        }));
        std::os::unix::fs::symlink("/dev/zero", root.join(CATALOG_DIR).join(ASSETS_FILE))
            .expect("link");
        let r = root.clone();
        assert!(returns_in_time(move || CatalogFiles::new(r)
            .annotations()
            .is_err()));
    }

    /// Writes never follow a symlinked `catalog/` or `history/` folder out
    /// of the project.
    #[cfg(unix)]
    #[test]
    fn catalogue_writes_never_follow_links_out_of_the_project() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tmp");
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).expect("mkdir");
        let term = Term {
            name: "Revenue".into(),
            ..Default::default()
        };

        let root = dir.path().join("a.hdw");
        fs::create_dir(&root).expect("mkdir");
        symlink(&outside, root.join(CATALOG_DIR)).expect("link");
        assert!(
            CatalogFiles::new(&root)
                .save_term(None, &term, Utc::now())
                .is_err()
        );
        assert_eq!(fs::read_dir(&outside).expect("ls").count(), 0);

        let root = dir.path().join("b.hdw");
        fs::create_dir(&root).expect("mkdir");
        symlink(&outside, root.join("history")).expect("link");
        assert!(
            CatalogFiles::new(&root)
                .save_term(None, &term, Utc::now())
                .is_err()
        );
        assert_eq!(fs::read_dir(&outside).expect("ls").count(), 0);

        // A plain project still works.
        let root = dir.path().join("c.hdw");
        fs::create_dir(&root).expect("mkdir");
        let files = CatalogFiles::new(&root);
        files.save_term(None, &term, Utc::now()).expect("save");
        assert_eq!(files.glossary().expect("read").len(), 1);
    }

    #[test]
    fn term_ids_are_readable_slugs() {
        assert_eq!(term_id("  Net Revenue (EUR) "), "net-revenue-eur");
        assert_eq!(term_id("Kunde/Größe"), "kunde-größe");
        assert_eq!(term_id("--"), "");
    }

    #[test]
    fn tags_are_trimmed_deduplicated_and_sorted() {
        let t =
            clean_tags(&["  sales".into(), "PII".into(), "pii".into(), "".into()]).expect("tags");
        assert_eq!(t, vec!["PII".to_string(), "sales".to_string()]);
        assert!(clean_tags(&["no;semicolons".into()]).is_err());
        assert!(clean_tags(&["x".repeat(41)]).is_err());
    }
}
