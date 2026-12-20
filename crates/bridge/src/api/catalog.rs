//! The data catalogue (Phase 9, ADR-0029): DTOs and calls over
//! `hds_governance::catalog`.
//!
//! The catalogue belongs to the open project: what people say about assets
//! is kept in its `catalog/` folder, and what this computer found in its
//! project database. Refreshing reads the project's files and the local
//! warehouses; a connection is read only when the person asks, through the
//! session they opened.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use hds_governance::catalog::{
    self, harvest, keys, suggest, Annotation, AssetKind, CatalogFiles, Classification,
    ColumnAnnotation, Entry, Filter, Harvest, Inventory, Retention, ScanReport, Sensitivity,
    SourceScan, Term,
};
use hds_project::Project;
use hds_warehouse::WarehouseStore;

use crate::api::connections::with_conn;
use crate::state;

// ---- DTOs ---------------------------------------------------------------------------------

pub struct CatalogFilterDto {
    /// Asset kind tokens (`warehouse_table`, `db_table`, `file`…); empty: all.
    pub kinds: Vec<String>,
    pub tags: Vec<String>,
    /// `public`, `internal`, `confidential`, `restricted`; empty: all.
    pub classifications: Vec<String>,
    /// `personal`, `contact`, `financial`, `health`, `secret`, `other`.
    pub sensitivities: Vec<String>,
    pub sensitive_only: bool,
    pub drift_only: bool,
    pub hide_missing: bool,
    pub owner: Option<String>,
    pub term: Option<String>,
}

pub struct CatalogHitDto {
    pub key: String,
    /// `None` for an asset known only from the project's annotations.
    pub kind: Option<String>,
    pub name: String,
    pub location: String,
    pub matched: Vec<String>,
    pub classification: Option<String>,
    pub sensitive: bool,
    pub tags: Vec<String>,
    pub owner: String,
    pub described: bool,
    pub open_drift: u32,
    pub missing: bool,
    /// Found on this computer (otherwise only annotated in the project).
    pub seen_here: bool,
}

pub struct CatalogFacetDto {
    pub value: String,
    pub count: u32,
}

pub struct CatalogSearchDto {
    pub hits: Vec<CatalogHitDto>,
    pub total: u32,
    pub tags: Vec<CatalogFacetDto>,
    pub owners: Vec<CatalogFacetDto>,
}

pub struct CatalogColumnNoteDto {
    pub column: String,
    pub description: String,
    pub sensitivity: Vec<String>,
    pub tags: Vec<String>,
    pub terms: Vec<String>,
}

pub struct CatalogAnnotationDto {
    pub description: String,
    pub owner: String,
    pub classification: Option<String>,
    pub tags: Vec<String>,
    pub sensitivity: Vec<String>,
    pub terms: Vec<String>,
    pub retention_days: Option<u32>,
    pub retention_note: String,
    /// Read only: when it was last saved.
    pub updated_at: String,
    pub columns: Vec<CatalogColumnNoteDto>,
}

pub struct CatalogSuggestionDto {
    pub sensitivity: String,
    /// The words of the column name that matched.
    pub matched: String,
}

pub struct CatalogAssetColumnDto {
    pub name: String,
    pub data_type: String,
    pub nullable: Option<bool>,
    /// What the source itself says (a data model's description).
    pub source_description: String,
    /// Sensitivities the column name suggests and nobody has set yet.
    pub suggestions: Vec<CatalogSuggestionDto>,
}

pub struct CatalogDriftDto {
    pub id: i64,
    pub detected_at: String,
    pub changes: Vec<String>,
    pub reviewed_at: Option<String>,
}

pub struct CatalogAssetDto {
    pub key: String,
    pub kind: Option<String>,
    pub name: String,
    pub source: String,
    pub location: String,
    pub detail: String,
    pub source_description: String,
    pub row_estimate: Option<i64>,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    pub missing_since: Option<String>,
    pub seen_here: bool,
    pub open_drift: u32,
    pub columns: Vec<CatalogAssetColumnDto>,
    pub annotation: CatalogAnnotationDto,
    pub drift: Vec<CatalogDriftDto>,
}

pub struct CatalogScanDto {
    pub seen: u32,
    pub added: u32,
    pub drifted: Vec<String>,
    pub missing: Vec<String>,
    pub returned: u32,
    pub errors: Vec<String>,
    /// Sources read only up to the limit.
    pub truncated: Vec<String>,
}

pub struct CatalogTermDto {
    /// Empty for a new term.
    pub id: String,
    pub name: String,
    pub definition: String,
    pub synonyms: Vec<String>,
    pub owner: String,
    pub updated_at: String,
    /// Assets (or their columns) that use it.
    pub used_by: u32,
}

pub struct CatalogSourceDto {
    pub source: String,
    pub scanned_at: String,
    pub assets: u32,
    pub truncated: bool,
    pub error: Option<String>,
}

// ---- helpers -------------------------------------------------------------------------------

fn with_project<T>(f: impl FnOnce(&Project) -> Result<T>) -> Result<T> {
    let st = state::get()?;
    let guard = st.project.lock();
    let p = guard
        .as_ref()
        .context("open or create a project to keep a catalogue")?;
    f(p)
}

fn files() -> Result<CatalogFiles> {
    with_project(|p| Ok(CatalogFiles::new(p.root())))
}

fn kind_tokens(kinds: &[String]) -> Result<Vec<AssetKind>> {
    kinds
        .iter()
        .map(|k| AssetKind::from_token(k).ok_or_else(|| anyhow!("unknown asset kind {k:?}")))
        .collect()
}

fn classification(token: &str) -> Result<Classification> {
    Classification::from_token(token).ok_or_else(|| anyhow!("unknown classification {token:?}"))
}

fn sensitivities(tokens: &[String]) -> Result<Vec<Sensitivity>> {
    tokens
        .iter()
        .map(|t| Sensitivity::from_token(t).ok_or_else(|| anyhow!("unknown sensitivity {t:?}")))
        .collect()
}

fn sens_tokens(s: &[Sensitivity]) -> Vec<String> {
    s.iter().map(|x| x.token().to_string()).collect()
}

fn filter(f: CatalogFilterDto) -> Result<Filter> {
    Ok(Filter {
        kinds: kind_tokens(&f.kinds)?,
        tags: f.tags,
        classifications: f
            .classifications
            .iter()
            .map(|c| classification(c))
            .collect::<Result<_>>()?,
        sensitivities: sensitivities(&f.sensitivities)?,
        sensitive_only: f.sensitive_only,
        drift_only: f.drift_only,
        hide_missing: f.hide_missing,
        owner: f.owner.filter(|o| !o.trim().is_empty()),
        term: f.term.filter(|t| !t.is_empty()),
    })
}

fn annotation_dto(a: Option<&Annotation>) -> CatalogAnnotationDto {
    let Some(a) = a else {
        return CatalogAnnotationDto {
            description: String::new(),
            owner: String::new(),
            classification: None,
            tags: Vec::new(),
            sensitivity: Vec::new(),
            terms: Vec::new(),
            retention_days: None,
            retention_note: String::new(),
            updated_at: String::new(),
            columns: Vec::new(),
        };
    };
    CatalogAnnotationDto {
        description: a.description.clone(),
        owner: a.owner.clone(),
        classification: a.classification.map(|c| c.token().to_string()),
        tags: a.tags.clone(),
        sensitivity: sens_tokens(&a.sensitivity),
        terms: a.terms.clone(),
        retention_days: a.retention.as_ref().and_then(|r| r.days),
        retention_note: a
            .retention
            .as_ref()
            .map(|r| r.note.clone())
            .unwrap_or_default(),
        updated_at: a.updated_at.clone(),
        columns: a
            .columns
            .iter()
            .map(|(name, c)| CatalogColumnNoteDto {
                column: name.clone(),
                description: c.description.clone(),
                sensitivity: sens_tokens(&c.sensitivity),
                tags: c.tags.clone(),
                terms: c.terms.clone(),
            })
            .collect(),
    }
}

/// The DTO back into an annotation, keeping what this version does not
/// edit (fields from newer versions) from `before`.
fn annotation_from(dto: CatalogAnnotationDto, before: Option<Annotation>) -> Result<Annotation> {
    let before = before.unwrap_or_default();
    let mut columns = BTreeMap::new();
    for c in dto.columns {
        let extra = before
            .columns
            .get(&c.column)
            .map(|b| b.extra.clone())
            .unwrap_or_default();
        columns.insert(
            c.column,
            ColumnAnnotation {
                description: c.description,
                sensitivity: sensitivities(&c.sensitivity)?,
                tags: c.tags,
                terms: c.terms,
                extra,
            },
        );
    }
    Ok(Annotation {
        description: dto.description,
        owner: dto.owner,
        classification: dto
            .classification
            .filter(|c| !c.is_empty())
            .map(|c| classification(&c))
            .transpose()?,
        tags: dto.tags,
        sensitivity: sensitivities(&dto.sensitivity)?,
        terms: dto.terms,
        retention: (dto.retention_days.is_some() || !dto.retention_note.trim().is_empty())
            .then_some(Retention {
                days: dto.retention_days,
                note: dto.retention_note,
            }),
        columns,
        upstream: before.upstream,
        downstream: before.downstream,
        updated_at: before.updated_at,
        extra: before.extra,
    })
}

fn scan_dto(r: ScanReport, sources: &[SourceScan]) -> CatalogScanDto {
    let n = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    CatalogScanDto {
        seen: n(r.seen),
        added: n(r.added.len()),
        drifted: r.drifted,
        missing: r.missing,
        returned: n(r.returned.len()),
        errors: r.errors,
        truncated: sources
            .iter()
            .filter(|s| s.truncated)
            .map(|s| s.source.clone())
            .collect(),
    }
}

fn asset_dto(
    key: &str,
    entry: Option<Entry>,
    ann: Option<&Annotation>,
    drift: Vec<catalog::DriftEvent>,
) -> CatalogAssetDto {
    let declared = |col: &str| -> Vec<Sensitivity> {
        let mut s: Vec<Sensitivity> = ann
            .and_then(|a| a.columns.get(col))
            .map(|c| c.sensitivity.clone())
            .unwrap_or_default();
        if let Some(a) = ann {
            s.extend(a.sensitivity.iter().copied());
        }
        s
    };
    let columns = entry
        .as_ref()
        .map(|e| {
            e.asset
                .columns
                .iter()
                .map(|c| {
                    let have = declared(&c.name);
                    CatalogAssetColumnDto {
                        name: c.name.clone(),
                        data_type: c.data_type.clone(),
                        nullable: c.nullable,
                        source_description: c.description.clone(),
                        suggestions: suggest::for_column(&c.name)
                            .into_iter()
                            .filter(|s| !have.contains(&s.sensitivity))
                            .map(|s| CatalogSuggestionDto {
                                sensitivity: s.sensitivity.token().into(),
                                matched: s.matched,
                            })
                            .collect(),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let drift = drift
        .into_iter()
        .map(|d| CatalogDriftDto {
            id: d.id,
            detected_at: d.detected_at,
            changes: d.changes.iter().map(|c| c.describe()).collect(),
            reviewed_at: d.reviewed_at,
        })
        .collect();
    match entry {
        Some(e) => CatalogAssetDto {
            key: key.to_string(),
            kind: Some(e.asset.kind.token().into()),
            name: e.asset.name,
            source: e.asset.source,
            location: e.asset.location,
            detail: e.asset.detail,
            source_description: e.asset.description,
            row_estimate: e.asset.row_estimate,
            first_seen: Some(e.first_seen),
            last_seen: Some(e.last_seen),
            missing_since: e.missing_since,
            seen_here: true,
            open_drift: e.open_drift,
            columns,
            annotation: annotation_dto(ann),
            drift,
        },
        None => CatalogAssetDto {
            key: key.to_string(),
            kind: None,
            name: catalog::name_from_key(key).to_string(),
            source: String::new(),
            location: key.to_string(),
            detail: String::new(),
            source_description: String::new(),
            row_estimate: None,
            first_seen: None,
            last_seen: None,
            missing_since: None,
            seen_here: false,
            open_drift: 0,
            columns,
            annotation: annotation_dto(ann),
            drift,
        },
    }
}

fn load_asset(key: &str) -> Result<CatalogAssetDto> {
    with_project(|p| {
        let inv = Inventory::new(p.database());
        let entry = inv.entry(key)?;
        let ann = CatalogFiles::new(p.root()).annotation(key)?;
        if entry.is_none() && ann.is_none() {
            bail!("the catalogue has nothing about {key}");
        }
        let drift = inv.drift(key, 50)?;
        Ok(asset_dto(key, entry, ann.as_ref(), drift))
    })
}

// ---- calls ---------------------------------------------------------------------------------

/// Reads the project's files and every local warehouse, and records what
/// changed. Warehouses removed since the last refresh have their assets
/// marked missing. A warehouse busy for more than two seconds is skipped
/// for this refresh and reported.
pub fn catalog_refresh() -> Result<CatalogScanDto> {
    let st = state::get()?;
    let mut h = Harvest::default();
    let store = WarehouseStore::new(st.paths.data_dir.join("warehouses"));
    let mut present = Vec::new();
    for info in store.list().map_err(|e| anyhow!(e.to_string()))? {
        present.push(keys::warehouse_source(&info.name));
        let ow = match crate::api::warehouse::open_warehouse(&info.name) {
            Ok(ow) => ow,
            Err(e) => {
                h.sources.push(SourceScan {
                    source: keys::warehouse_source(&info.name),
                    complete: false,
                    truncated: false,
                    error: Some(e.to_string()),
                });
                continue;
            }
        };
        let Some(wh) = ow.warehouse.try_lock_for(Duration::from_secs(2)) else {
            h.sources.push(SourceScan {
                source: keys::warehouse_source(&info.name),
                complete: false,
                truncated: false,
                error: Some("busy with other work; refresh again later".into()),
            });
            continue;
        };
        h.extend(harvest::warehouse(&info.name, &wh));
    }
    with_project(|p| {
        let inv = Inventory::new(p.database());
        for s in inv.sources_with_prefix("warehouse:")? {
            if !present.contains(&s) {
                h.sources.push(SourceScan {
                    source: s,
                    complete: true,
                    truncated: false,
                    error: None,
                });
            }
        }
        h.extend(harvest::project(p.root(), &p.datasets()?));
        let r = inv.apply_scan(&h.sources, &h.assets, Utc::now())?;
        crate::api::lineage::invalidate();
        Ok(scan_dto(r, &h.sources))
    })
}

/// Reads tables and views of one database of the open connection `id`, up
/// to `max_objects` (1 to 10,000). `database` defaults to the session's
/// current database.
pub fn catalog_scan_connection(
    id: String,
    database: Option<String>,
    max_objects: u32,
) -> Result<CatalogScanDto> {
    let st = state::get()?;
    // Fails early, before the scan, when no project is open.
    with_project(|_| Ok(()))?;
    let name = st.store.lock().get_connection(&id)?.name;
    let max = usize::try_from(max_objects.clamp(1, 10_000)).unwrap_or(10_000);
    let session = st.sessions.lock().get(&id).cloned().ok_or_else(|| {
        anyhow!("connect to {name} first; the catalogue reads only open connections")
    })?;
    let database = match database.filter(|d| !d.is_empty()) {
        Some(d) => d,
        None => {
            let current = session.current_database.lock().clone();
            if current.is_empty() {
                with_conn(&id, |c, _| c.list_databases())?
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow!("{name} lists no database to read"))?
            } else {
                current
            }
        }
    };
    let h = with_conn(&id, |c, _| {
        Ok(harvest::connection(&name, c, &database, max))
    })?;
    with_project(|p| {
        let r = Inventory::new(p.database()).apply_scan(&h.sources, &h.assets, Utc::now())?;
        crate::api::lineage::invalidate();
        Ok(scan_dto(r, &h.sources))
    })
}

pub fn catalog_search(
    query: String,
    filter_dto: CatalogFilterDto,
    limit: u32,
) -> Result<CatalogSearchDto> {
    let f = filter(filter_dto)?;
    with_project(|p| {
        let entries = Inventory::new(p.database()).entries()?;
        let files = CatalogFiles::new(p.root());
        let anns = files.annotations()?;
        let gloss = files.glossary()?;
        let limit = usize::try_from(limit.clamp(1, 2_000)).unwrap_or(2_000);
        let r = catalog::search(&entries, &anns, &gloss, &query, &f, limit);
        let by_key: BTreeMap<&str, &Entry> =
            entries.iter().map(|e| (e.asset.key.as_str(), e)).collect();
        let hits = r
            .hits
            .into_iter()
            .map(|h| {
                let e = by_key.get(h.key.as_str());
                let a = anns.get(&h.key);
                CatalogHitDto {
                    kind: e.map(|e| e.asset.kind.token().to_string()),
                    name: e.map_or_else(
                        || catalog::name_from_key(&h.key).to_string(),
                        |e| e.asset.name.clone(),
                    ),
                    location: e.map_or_else(|| h.key.clone(), |e| e.asset.location.clone()),
                    matched: h.matched,
                    classification: a.and_then(|a| a.classification).map(|c| c.token().into()),
                    sensitive: a.is_some_and(Annotation::is_sensitive),
                    tags: a.map(|a| a.tags.clone()).unwrap_or_default(),
                    owner: a.map(|a| a.owner.clone()).unwrap_or_default(),
                    described: a.is_some_and(|a| !a.description.is_empty())
                        || e.is_some_and(|e| !e.asset.description.is_empty()),
                    open_drift: e.map_or(0, |e| e.open_drift),
                    missing: e.is_some_and(|e| e.missing_since.is_some()),
                    seen_here: e.is_some(),
                    key: h.key,
                }
            })
            .collect();
        let fac = catalog::facets(&anns);
        let facet = |v: Vec<(String, u32)>| {
            v.into_iter()
                .map(|(value, count)| CatalogFacetDto { value, count })
                .collect()
        };
        Ok(CatalogSearchDto {
            hits,
            total: u32::try_from(r.total).unwrap_or(u32::MAX),
            tags: facet(fac.tags),
            owners: facet(fac.owners),
        })
    })
}

pub fn catalog_asset(key: String) -> Result<CatalogAssetDto> {
    load_asset(&key)
}

/// Replaces what is said about `key`. Returns the asset as now known.
pub fn catalog_save_annotation(
    key: String,
    annotation: CatalogAnnotationDto,
) -> Result<CatalogAssetDto> {
    let files = files()?;
    let before = files.annotation(&key)?;
    let ann = annotation_from(annotation, before)?;
    files.save_annotation(&key, &ann, Utc::now())?;
    load_asset(&key)
}

/// Moves what is said about `from` to `to` (the asset was renamed at its
/// source).
pub fn catalog_move_annotation(from: String, to: String) -> Result<CatalogAssetDto> {
    files()?.move_annotation(&from, &to)?;
    load_asset(&to)
}

/// Marks the asset's schema changes as reviewed.
pub fn catalog_review_drift(key: String) -> Result<CatalogAssetDto> {
    with_project(|p| {
        Inventory::new(p.database()).review_drift(&key, Utc::now())?;
        Ok(())
    })?;
    load_asset(&key)
}

/// Removes a missing asset from this computer's catalogue. What the project
/// says about it is kept.
pub fn catalog_forget(key: String) -> Result<()> {
    with_project(|p| Ok(Inventory::new(p.database()).forget(&key)?))
}

pub fn catalog_glossary() -> Result<Vec<CatalogTermDto>> {
    let files = files()?;
    let anns = files.annotations()?;
    let mut out: Vec<CatalogTermDto> = files
        .glossary()?
        .into_iter()
        .map(|(id, t)| CatalogTermDto {
            used_by: u32::try_from(
                anns.values()
                    .filter(|a| a.all_terms().contains(id.as_str()))
                    .count(),
            )
            .unwrap_or(u32::MAX),
            id,
            name: t.name,
            definition: t.definition,
            synonyms: t.synonyms,
            owner: t.owner,
            updated_at: t.updated_at,
        })
        .collect();
    out.sort_by_key(|t| t.name.to_lowercase());
    Ok(out)
}

/// Adds a term (empty `id`) or changes one.
pub fn catalog_save_term(term: CatalogTermDto) -> Result<CatalogTermDto> {
    let files = files()?;
    let id = (!term.id.is_empty()).then_some(term.id.as_str());
    let before = match id {
        Some(id) => files.glossary()?.remove(id),
        None => None,
    };
    let (id, t) = files.save_term(
        id,
        &Term {
            name: term.name,
            definition: term.definition,
            synonyms: term.synonyms,
            owner: term.owner,
            updated_at: String::new(),
            extra: before.map(|b| b.extra).unwrap_or_default(),
        },
        Utc::now(),
    )?;
    catalog_glossary()?
        .into_iter()
        .find(|x| x.id == id)
        .ok_or_else(|| anyhow!("term {} was saved but cannot be read back", t.name))
}

/// Removes a term that no asset uses.
pub fn catalog_delete_term(id: String) -> Result<()> {
    Ok(files()?.delete_term(&id)?)
}

/// When each source was last read, and with what result.
pub fn catalog_sources() -> Result<Vec<CatalogSourceDto>> {
    with_project(|p| {
        Ok(Inventory::new(p.database())
            .scans()?
            .into_iter()
            .map(|s| CatalogSourceDto {
                source: s.source,
                scanned_at: s.scanned_at,
                assets: s.assets,
                truncated: s.truncated,
                error: s.error,
            })
            .collect())
    })
}
