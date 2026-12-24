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

/// The most a workbook may declare it unpacks to. A sheet is held in memory
/// whole while it is read, and a small, highly compressed workbook can
/// declare gigabytes (HDS-094).
pub const MAX_UNPACKED_WORKBOOK_BYTES: u128 = 1024 * 1024 * 1024;

/// Refuse a zip-based workbook (`.xlsx`, `.xlsm`, `.ods`) whose entries
/// declare more than [`MAX_UNPACKED_WORKBOOK_BYTES`]. Other formats (`.xls`)
/// are not zip files and are left to the reader.
fn check_unpacked_size(path: &Path) -> FileEngineResult<()> {
    // Only a regular file: a FIFO or a device would block or never end (F62).
    let file = hds_core::fs_guard::open_regular(path).map_err(|e| FileEngineError::io(path, e))?;
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return Ok(());
    };
    // The central directory records every entry's size, also for entries
    // written with a data descriptor.
    let mut total: u128 = 0;
    for i in 0..archive.len() {
        let size = archive
            .by_index_raw(i)
            .map_err(|e| FileEngineError::Spreadsheet(e.to_string()))?
            .size();
        total = total.saturating_add(u128::from(size));
    }
    match total {
        n if n <= MAX_UNPACKED_WORKBOOK_BYTES => Ok(()),
        _ => Err(FileEngineError::Spreadsheet(format!(
            "{} unpacks to more than {} MiB, more than the app reads",
            path.display(),
            MAX_UNPACKED_WORKBOOK_BYTES / (1024 * 1024)
        ))),
    }
}

impl Workbook {
    pub fn open(path: &Path) -> FileEngineResult<Self> {
        crate::format::check_local_path(path)?;
        if !path.exists() {
            return Err(FileEngineError::NotFound(path.display().to_string()));
        }
        check_unpacked_size(path)?;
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

    /// A zip whose single entry declares `declared` unpacked bytes while
    /// holding a few: what a compression bomb looks like to the size check.
    fn zip_declaring(declared: u32) -> Vec<u8> {
        let name = b"xl/worksheets/sheet1.xml";
        let data = b"<x/>";
        let crc = 0u32;
        let mut z = Vec::new();
        let header = |z: &mut Vec<u8>, central: bool| {
            z.extend_from_slice(if central {
                b"PK\x01\x02"
            } else {
                b"PK\x03\x04"
            });
            if central {
                z.extend_from_slice(&20u16.to_le_bytes());
            }
            z.extend_from_slice(&20u16.to_le_bytes()); // version needed
            z.extend_from_slice(&0u16.to_le_bytes()); // flags
            z.extend_from_slice(&8u16.to_le_bytes()); // deflate
            z.extend_from_slice(&0u32.to_le_bytes()); // time, date
            z.extend_from_slice(&crc.to_le_bytes());
            z.extend_from_slice(&(data.len() as u32).to_le_bytes());
            z.extend_from_slice(&declared.to_le_bytes());
            z.extend_from_slice(&(name.len() as u16).to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes()); // extra
            if central {
                z.extend_from_slice(&[0u8; 12]); // comment, disk, attributes
                z.extend_from_slice(&0u32.to_le_bytes()); // local header offset
            }
            z.extend_from_slice(name);
        };
        header(&mut z, false);
        z.extend_from_slice(data);
        let cd_start = z.len() as u32;
        header(&mut z, true);
        let cd_len = z.len() as u32 - cd_start;
        z.extend_from_slice(b"PK\x05\x06");
        z.extend_from_slice(&[0u8; 4]);
        z.extend_from_slice(&1u16.to_le_bytes());
        z.extend_from_slice(&1u16.to_le_bytes());
        z.extend_from_slice(&cd_len.to_le_bytes());
        z.extend_from_slice(&cd_start.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z
    }

    #[test]
    fn a_workbook_that_unpacks_to_too_much_is_refused_before_reading() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bomb = dir.path().join("bomb.xlsx");
        std::fs::write(&bomb, zip_declaring(u32::MAX)).expect("write");
        let e = Workbook::open(&bomb).err().expect("refused");
        assert!(
            e.to_string().contains("unpacks to more than 1024 MiB"),
            "{e}"
        );
        let small = dir.path().join("small.xlsx");
        std::fs::write(&small, zip_declaring(4)).expect("write");
        check_unpacked_size(&small).expect("a small workbook passes the size check");
    }
}
