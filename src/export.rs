//! Export of the video list (File > Export Video List...): chosen fields of every video to .xlsx, .csv or .json.

use crate::db::{Db, Filter};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Title,
    Actors,
    Tags,
    Path,
    Length,
    Quality,
    Size,
}

impl Field {
    pub const ALL: [Field; 7] =
        [Field::Title, Field::Actors, Field::Tags, Field::Path, Field::Length, Field::Quality, Field::Size];

    /// Checkbox label and csv / xlsx column header.
    pub fn label(self) -> &'static str {
        match self {
            Field::Title => "Title",
            Field::Actors => "Actors",
            Field::Tags => "Tags",
            Field::Path => "File path",
            Field::Length => "Length",
            Field::Quality => "Quality",
            Field::Size => "Size (bytes)",
        }
    }

    /// Name used by the MCP tool and as the JSON key.
    pub fn key(self) -> &'static str {
        match self {
            Field::Title => "title",
            Field::Actors => "actors",
            Field::Tags => "tags",
            Field::Path => "path",
            Field::Length => "length_seconds",
            Field::Quality => "quality",
            Field::Size => "size_bytes",
        }
    }

    pub fn parse(s: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.key() == s || (*f == Field::Length && s == "length") || (*f == Field::Size && s == "size"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Xlsx,
    Csv,
    Json,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Xlsx, Format::Csv, Format::Json];

    pub fn ext(self) -> &'static str {
        match self {
            Format::Xlsx => "xlsx",
            Format::Csv => "csv",
            Format::Json => "json",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Xlsx => "Excel (.xlsx)",
            Format::Csv => "CSV (.csv)",
            Format::Json => "JSON (.json)",
        }
    }

    pub fn parse(s: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.ext() == s.trim_start_matches('.').to_ascii_lowercase())
    }
}

struct Row {
    title: String,
    actors: Vec<String>,
    tags: Vec<String>,
    path: String,
    length: f64,
    quality: String,
    size: i64,
}

/// "1920x1080 (1080p)", empty when the resolution is unknown.
fn quality(width: i64, height: i64) -> String {
    if width <= 0 || height <= 0 {
        String::new()
    } else {
        format!("{width}x{height} ({height}p)")
    }
}

fn collect(db: &Db) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for v in db.list_videos(&Filter::default())? {
        rows.push(Row {
            actors: db.cast(v.id)?.into_iter().map(|a| format!("{} {}", a.first, a.last).trim().to_string()).collect(),
            tags: db.video_tags(v.id)?.into_iter().map(|t| t.name).collect(),
            quality: quality(v.width, v.height),
            title: v.title,
            path: v.path,
            length: v.length,
            size: v.file_size,
        });
    }
    Ok(rows)
}

/// Text of one cell in csv / xlsx (lists are joined with "; ").
fn cell(r: &Row, f: Field) -> String {
    match f {
        Field::Title => r.title.clone(),
        Field::Actors => r.actors.join("; "),
        Field::Tags => r.tags.join("; "),
        Field::Path => r.path.clone(),
        Field::Length => crate::app::fmt_time(r.length),
        Field::Quality => r.quality.clone(),
        Field::Size => r.size.to_string(),
    }
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Text that Excel would run as a formula (`=cmd|...`, `+`, `-`, `@`) gets a leading `'`; titles and tags come from file names.
fn csv_text(s: String) -> String {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s
    }
}

/// UTF-8 with BOM so Excel reads non-Latin text correctly.
fn csv(rows: &[Row], fields: &[Field]) -> String {
    let mut out = String::from('\u{feff}');
    let header: Vec<String> = fields.iter().map(|f| csv_escape(f.label())).collect();
    out.push_str(&header.join(","));
    out.push_str("\r\n");
    for r in rows {
        let line: Vec<String> = fields
            .iter()
            .map(|f| csv_escape(&if *f == Field::Size { cell(r, *f) } else { csv_text(cell(r, *f)) }))
            .collect();
        out.push_str(&line.join(","));
        out.push_str("\r\n");
    }
    out
}

fn json_rows(rows: &[Row], fields: &[Field]) -> Value {
    Value::Array(
        rows.iter()
            .map(|r| {
                let mut m = Map::new();
                for f in fields {
                    let v = match f {
                        Field::Title => json!(r.title),
                        Field::Actors => json!(r.actors),
                        Field::Tags => json!(r.tags),
                        Field::Path => json!(r.path),
                        Field::Length => json!(r.length),
                        Field::Quality => json!(r.quality),
                        Field::Size => json!(r.size),
                    };
                    m.insert(f.key().to_string(), v);
                }
                Value::Object(m)
            })
            .collect(),
    )
}

fn xlsx(rows: &[Row], fields: &[Field], path: &Path) -> Result<()> {
    use rust_xlsxwriter::{Format, Workbook};
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    let bold = Format::new().set_bold();
    for (c, f) in fields.iter().enumerate() {
        ws.write_with_format(0, c as u16, f.label(), &bold)?;
    }
    for (i, r) in rows.iter().enumerate() {
        let row = i as u32 + 1;
        for (c, f) in fields.iter().enumerate() {
            if *f == Field::Size {
                ws.write_number(row, c as u16, r.size as f64)?;
            } else {
                ws.write_string(row, c as u16, cell(r, *f))?;
            }
        }
    }
    ws.autofit();
    wb.save(path)?;
    Ok(())
}

/// Writes every video of the catalog with the chosen `fields` (always in `Field::ALL` order); returns the row count.
pub fn export(db: &Db, fields: &[Field], format: Format, path: &Path) -> Result<usize> {
    let fields: Vec<Field> = Field::ALL.into_iter().filter(|f| fields.contains(f)).collect();
    if fields.is_empty() {
        bail!("Choose at least one field to export");
    }
    let rows = collect(db)?;
    match format {
        Format::Csv => std::fs::write(path, csv(&rows, &fields))?,
        Format::Json => std::fs::write(path, serde_json::to_string_pretty(&json_rows(&rows, &fields))?)?,
        Format::Xlsx => xlsx(&rows, &fields, path)?,
    }
    Ok(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        let db = Db::load_memory(None).unwrap();
        let a = db.insert_video("c:/v/a.mp4", "Alpha, \"the\" first", 3725.0, None, 0, 1000, None).unwrap();
        db.set_resolution(a, 1920, 1080).unwrap();
        db.add_video_tag(a, "night").unwrap();
        db.add_video_tag(a, "city").unwrap();
        let actor = db.insert_actor("Ann", "Lee").unwrap();
        db.add_cast(a, actor).unwrap();
        db.insert_video("c:/v/b.mp4", "Бета", 60.0, None, 0, 2000, None).unwrap();
        db
    }

    fn tmp(ext: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("fvc_export_{}_{}.{ext}", std::process::id(), ext))
    }

    #[test]
    fn csv_has_bom_quotes_and_chosen_columns() {
        let p = tmp("csv");
        let n = export(&db(), &[Field::Size, Field::Title, Field::Tags, Field::Quality], Format::Csv, &p).unwrap();
        assert_eq!(n, 2);
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(s.starts_with('\u{feff}'));
        let lines: Vec<&str> = s.trim_start_matches('\u{feff}').split("\r\n").collect();
        assert_eq!(lines[0], "Title,Tags,Quality,Size (bytes)");
        assert_eq!(lines[1], "\"Alpha, \"\"the\"\" first\",city; night,1920x1080 (1080p),1000");
        assert_eq!(lines[2], "Бета,,,2000");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn csv_neutralizes_formulas() {
        let db = db();
        db.insert_video("c:/v/c.mp4", "=HYPERLINK(\"http://x\")", 1.0, None, 0, 5, None).unwrap();
        db.insert_video("c:/v/d.mp4", "-1+1", 1.0, None, 0, 5, None).unwrap();
        let p = tmp("formula.csv");
        export(&db, &[Field::Title, Field::Size], Format::Csv, &p).unwrap();
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(s.contains("\r\n\"'=HYPERLINK(\"\"http://x\"\")\",5\r\n"), "{s}");
        assert!(s.contains("\r\n'-1+1,5\r\n"), "{s}");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn json_contains_only_chosen_keys() {
        let p = tmp("json");
        export(&db(), &[Field::Actors, Field::Length, Field::Path], Format::Json, &p).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let first = &v[0];
        assert_eq!(first["actors"], json!(["Ann Lee"]));
        assert_eq!(first["length_seconds"], json!(3725.0));
        assert_eq!(first["path"], "c:/v/a.mp4");
        assert_eq!(first.as_object().unwrap().len(), 3);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn xlsx_is_a_zip_file() {
        let p = tmp("xlsx");
        assert_eq!(export(&db(), &Field::ALL, Format::Xlsx, &p).unwrap(), 2);
        assert_eq!(&std::fs::read(&p).unwrap()[..2], b"PK");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn needs_a_field() {
        let err = export(&db(), &[], Format::Csv, &tmp("none")).unwrap_err();
        assert!(err.to_string().contains("at least one field"));
    }

    #[test]
    fn parses_names() {
        assert_eq!(Field::parse("length"), Some(Field::Length));
        assert_eq!(Field::parse("size_bytes"), Some(Field::Size));
        assert_eq!(Field::parse("nope"), None);
        assert_eq!(Format::parse(".XLSX"), Some(Format::Xlsx));
        assert_eq!(Format::parse("txt"), None);
    }
}
