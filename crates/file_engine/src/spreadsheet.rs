//! Excel (XLSX/XLSM/XLSB/XLS) and OpenDocument spreadsheets via calamine.
//!
//! calamine materialises one worksheet at a time; the most recently read
//! sheet is cached so paging through it does not re-parse the file. Excel's
//! own limits (1,048,576 rows) bound memory use; very large sheets are better
//! exported to Parquet (planned).

use crate::error::{FileEngineError, FileEngineResult};
use calamine::{Data, DataType, Range, Reader, Sheets, open_workbook_auto};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetPage {
    pub sheet: String,
    pub total_rows: u64,
    pub total_columns: u32,
    /// Column headers: first row when `first_row_is_header`, else A, B, C...
    pub headers: Vec<String>,
    /// Inferred type per column: INTEGER, DOUBLE, BOOLEAN, DATETIME, VARCHAR, EMPTY.
    pub inferred_types: Vec<String>,
    pub offset: u64,
    pub rows: Vec<Vec<Option<String>>>,
    /// Formulas for cells on this page: (row index within page, column, formula).
    pub formulas: Vec<(u32, u32, String)>,
    /// Number of cells that evaluate to an Excel error (#DIV/0!, #N/A, ...).
    pub error_cells: u32,
}

struct CachedSheet {
    name: String,
    data: Range<Data>,
    formulas: Option<Range<String>>,
}

pub struct Workbook {
    sheets: Sheets<BufReader<File>>,
    cache: Option<CachedSheet>,
}

/// Spreadsheet-style column name: 0 -> A, 25 -> Z, 26 -> AA.
pub fn column_letter(mut idx: u32) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (idx % 26) as u8);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn cell_text(c: &Data) -> Option<String> {
    match c {
        Data::Empty => None,
        Data::DateTime(_) => c
            .as_datetime()
            .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
            .or_else(|| Some(c.to_string())),
        Data::Error(e) => Some(format!("#{e:?}")),
        other => Some(other.to_string()),
    }
}

fn cell_type(c: &Data) -> &'static str {
    match c {
        Data::Int(_) => "INTEGER",
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => "INTEGER",
        Data::Float(_) => "DOUBLE",
        Data::Bool(_) => "BOOLEAN",
        Data::DateTime(_) | Data::DateTimeIso(_) => "DATETIME",
        Data::Empty => "EMPTY",
        _ => "VARCHAR",
    }
}

fn merge_types(a: &'static str, b: &'static str) -> &'static str {
    match (a, b) {
        (x, "EMPTY") | ("EMPTY", x) => x,
        (x, y) if x == y => x,
        ("INTEGER", "DOUBLE") | ("DOUBLE", "INTEGER") => "DOUBLE",
        _ => "VARCHAR",
    }
}

impl Workbook {
    pub fn open(path: &Path) -> FileEngineResult<Self> {
        crate::format::check_local_path(path)?;
        if !path.exists() {
            return Err(FileEngineError::NotFound(path.display().to_string()));
        }
        let sheets =
            open_workbook_auto(path).map_err(|e| FileEngineError::Spreadsheet(e.to_string()))?;
        Ok(Self {
            sheets,
            cache: None,
        })
    }

    pub fn sheet_names(&self) -> Vec<String> {
        self.sheets.sheet_names()
    }

    fn load(&mut self, sheet: &str) -> FileEngineResult<&CachedSheet> {
        let hit = self.cache.as_ref().is_some_and(|c| c.name == sheet);
        if !hit {
            let data = self
                .sheets
                .worksheet_range(sheet)
                .map_err(|e| FileEngineError::Spreadsheet(e.to_string()))?;
            // Formulas are optional: some formats/sheets have none.
            let formulas = self.sheets.worksheet_formula(sheet).ok();
            self.cache = Some(CachedSheet {
                name: sheet.to_string(),
                data,
                formulas,
            });
        }
        self.cache
            .as_ref()
            .ok_or_else(|| FileEngineError::Spreadsheet("sheet cache unavailable".into()))
    }

    pub fn page(
        &mut self,
        sheet: &str,
        offset: u64,
        limit: u32,
        first_row_is_header: bool,
    ) -> FileEngineResult<SheetPage> {
        let cached = self.load(sheet)?;
        let (height, width) = cached.data.get_size();
        let start = cached.data.start().unwrap_or((0, 0));
        let header_rows = usize::from(first_row_is_header && height > 0);
        let all_rows: Vec<&[Data]> = cached.data.rows().collect();

        let headers: Vec<String> = (0..width)
            .map(|c| {
                if header_rows == 1 {
                    all_rows[0]
                        .get(c)
                        .and_then(cell_text)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| column_letter(start.1 + c as u32))
                } else {
                    column_letter(start.1 + c as u32)
                }
            })
            .collect();

        // Type inference over (up to) the first 1000 data rows.
        let mut types = vec!["EMPTY"; width];
        for row in all_rows.iter().skip(header_rows).take(1000) {
            for (c, cell) in row.iter().enumerate() {
                types[c] = merge_types(types[c], cell_type(cell));
            }
        }

        let data_rows = height.saturating_sub(header_rows);
        let from = (offset as usize).min(data_rows);
        let to = (from + limit.clamp(1, 10_000) as usize).min(data_rows);
        let mut error_cells = 0;
        let rows: Vec<Vec<Option<String>>> = all_rows[header_rows + from..header_rows + to]
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| {
                        if matches!(c, Data::Error(_)) {
                            error_cells += 1;
                        }
                        cell_text(c)
                    })
                    .collect()
            })
            .collect();

        let mut formulas = Vec::new();
        if let Some(f) = &cached.formulas {
            for (r, c, text) in f.used_cells() {
                if text.is_empty() {
                    continue;
                }
                // Translate formula-range coordinates into data-range coordinates.
                let abs_r = f.start().map(|s| s.0 as usize).unwrap_or(0) + r;
                let abs_c = f.start().map(|s| s.1 as usize).unwrap_or(0) + c;
                let data_r = abs_r.checked_sub(start.0 as usize + header_rows);
                let data_c = abs_c.checked_sub(start.1 as usize);
                if let (Some(dr), Some(dc)) = (data_r, data_c)
                    && dr >= from
                    && dr < to
                {
                    formulas.push(((dr - from) as u32, dc as u32, text.clone()));
                }
            }
        }

        Ok(SheetPage {
            sheet: sheet.to_string(),
            total_rows: data_rows as u64,
            total_columns: width as u32,
            headers,
            inferred_types: types.into_iter().map(|t| t.to_string()).collect(),
            offset: from as u64,
            rows,
            formulas,
            error_cells,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_xlsxwriter::{Formula, Workbook as XlsxWriter};

    fn fixture(dir: &Path) -> std::path::PathBuf {
        let p = dir.join("book.xlsx");
        let mut wb = XlsxWriter::new();
        let s1 = wb.add_worksheet();
        s1.set_name("Sales").expect("name");
        s1.write_string(0, 0, "region").expect("w");
        s1.write_string(0, 1, "amount").expect("w");
        s1.write_string(0, 2, "double").expect("w");
        for i in 0..120u32 {
            s1.write_string(i + 1, 0, format!("R{}", i % 4)).expect("w");
            s1.write_number(i + 1, 1, f64::from(i) * 1.5).expect("w");
            s1.write_formula(i + 1, 2, Formula::new(format!("=B{}*2", i + 2)))
                .expect("w");
        }
        let s2 = wb.add_worksheet();
        s2.set_name("Ünïcode ✓").expect("name");
        s2.write_string(0, 0, "日本語").expect("w");
        s2.write_boolean(1, 0, true).expect("w");
        wb.save(&p).expect("save");
        p
    }

    #[test]
    fn reads_sheets_headers_types_and_pages() {
        let d = tempfile::tempdir().expect("tempdir");
        let mut wb = Workbook::open(&fixture(d.path())).expect("open");
        assert_eq!(wb.sheet_names(), vec!["Sales", "Ünïcode ✓"]);
        let p = wb.page("Sales", 100, 50, true).expect("page");
        assert_eq!(p.total_rows, 120);
        assert_eq!(p.headers, vec!["region", "amount", "double"]);
        assert_eq!(p.inferred_types[0], "VARCHAR");
        assert_eq!(p.inferred_types[1], "DOUBLE");
        assert_eq!(p.rows.len(), 20);
        assert_eq!(p.rows[0][0].as_deref(), Some("R0"));
        assert!(
            p.formulas
                .iter()
                .any(|(r, c, f)| *r == 0 && *c == 2 && f.contains("B102"))
        );

        let raw = wb.page("Sales", 0, 5, false).expect("raw");
        assert_eq!(raw.headers, vec!["A", "B", "C"]);
        assert_eq!(raw.rows[0][0].as_deref(), Some("region"));

        let u = wb.page("Ünïcode ✓", 0, 10, true).expect("unicode");
        assert_eq!(u.headers, vec!["日本語"]);
        assert_eq!(u.inferred_types[0], "BOOLEAN");
    }

    #[test]
    fn missing_sheet_and_corrupt_file() {
        let d = tempfile::tempdir().expect("tempdir");
        let mut wb = Workbook::open(&fixture(d.path())).expect("open");
        assert!(wb.page("Nope", 0, 10, true).is_err());
        let bad = d.path().join("bad.xlsx");
        std::fs::write(&bad, b"PK\x03\x04garbage").expect("write");
        assert!(Workbook::open(&bad).is_err());
    }

    #[test]
    fn letters() {
        assert_eq!(column_letter(0), "A");
        assert_eq!(column_letter(25), "Z");
        assert_eq!(column_letter(26), "AA");
        assert_eq!(column_letter(701), "ZZ");
        assert_eq!(column_letter(702), "AAA");
    }
}
