//! A CSV reader for files people actually have: comma, semicolon or tab; quoted cells; a
//! byte-order mark; comment lines; ragged rows; an optional units row under the header.

/// Largest number of columns accepted. A file wider than this is refused, not truncated.
pub const MAX_COLUMNS: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub delimiter: char,
    pub headers: Vec<String>,
    /// True if the file had no header row and the names were made up ("col1", ...).
    pub headers_invented: bool,
    /// A second header row holding units, if one was found.
    pub units_row: Option<Vec<String>>,
    pub rows: Vec<Vec<String>>,
    /// Lines that were skipped: those starting with '#', a spreadsheet's "sep=," line, and
    /// lines after the data that aren't rows (a logger's "SESSION_UPLOADED").
    pub comments: usize,
    /// Rows with a different number of cells than the header. Kept, padded or cut.
    pub ragged: usize,
    /// True if a semicolon-separated file writes decimals with a comma ("1,5").
    pub decimal_comma: bool,
}

pub fn is_number(cell: &str) -> bool {
    number(cell, false).is_some()
}

/// Parse one cell as a number. Empty and the usual "no value" words are None.
pub fn number(cell: &str, decimal_comma: bool) -> Option<f64> {
    let c = cell.trim();
    if c.is_empty() {
        return None;
    }
    let parsed = if decimal_comma && c.contains(',') && !c.contains('.') {
        c.replace(',', ".").parse::<f64>()
    } else {
        c.parse::<f64>()
    };
    match parsed {
        Ok(v) if v.is_finite() => Some(v),
        _ => {
            // Hex integers, as status words are often logged.
            let h = c.strip_prefix("0x").or_else(|| c.strip_prefix("0X"))?;
            u64::from_str_radix(h, 16).ok().map(|v| v as f64)
        }
    }
}

/// True for cells that mean "no sample here".
pub fn is_missing(cell: &str) -> bool {
    matches!(
        cell.trim().to_ascii_lowercase().as_str(),
        "" | "nan" | "null" | "none" | "na" | "n/a" | "-" | "--"
    )
}

fn sniff(line: &str) -> char {
    let mut counts = [(',', 0usize), (';', 0), ('\t', 0)];
    let mut quoted = false;
    for ch in line.chars() {
        if ch == '"' {
            quoted = !quoted;
        } else if !quoted {
            for c in counts.iter_mut() {
                if c.0 == ch {
                    c.1 += 1;
                }
            }
        }
    }
    // Ties go to the comma.
    let mut best = counts[0];
    for c in &counts[1..] {
        if c.1 > best.1 {
            best = *c;
        }
    }
    best.0
}

fn records(text: &str, delimiter: char) -> (Vec<Vec<String>>, usize) {
    let mut out = Vec::new();
    let mut comments = 0;
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut at_line_start = true;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if at_line_start && !quoted && ch == '#' {
            for c in chars.by_ref() {
                if c == '\n' {
                    break;
                }
            }
            comments += 1;
            continue;
        }
        at_line_start = false;
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cell.push(ch);
            }
            continue;
        }
        match ch {
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut cell).trim().to_string());
                if !(row.len() == 1 && row[0].is_empty()) {
                    out.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
                at_line_start = true;
            }
            c if c == delimiter => row.push(std::mem::take(&mut cell).trim().to_string()),
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell.trim().to_string());
        if !(row.len() == 1 && row[0].is_empty()) {
            out.push(row);
        }
    }
    (out, comments)
}

pub fn parse(text: &str) -> Result<Table, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Excel writes "sep=," as the first line to name the delimiter, and some loggers copy it.
    let mut skipped = 0;
    let (text, named) = match text.split_once('\n') {
        Some((line, rest)) if line.trim().to_ascii_lowercase().starts_with("sep=") && line.trim().chars().count() == 5 => {
            skipped += 1;
            (rest, line.trim().chars().nth(4))
        }
        _ => (text, None),
    };
    let first = text
        .lines()
        .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .ok_or("the file has no rows")?;
    let delimiter = named.unwrap_or_else(|| sniff(first));
    let (mut rows, comments) = records(text, delimiter);
    let mut comments = comments + skipped;
    if rows.is_empty() {
        return Err("the file has no rows".into());
    }
    let width = rows[0].len();
    // A line or two of words after the data, with none of the delimiters a row has: a footer,
    // such as a logger's "SESSION_UPLOADED". Not a row.
    while width > 2 && rows.len() > 2 && rows.last().is_some_and(|r| r.len() == 1 && !is_number(&r[0])) {
        rows.pop();
        comments += 1;
    }
    if width > MAX_COLUMNS {
        return Err(format!("{width} columns; the limit is {MAX_COLUMNS}"));
    }
    // A trailing delimiter on every line makes one empty last column. Drop it.
    let trailing_empty = width > 1 && rows.iter().all(|r| r.len() < width || r[width - 1].is_empty());
    let width = if trailing_empty { width - 1 } else { width };
    let mut ragged = 0;
    for r in rows.iter_mut() {
        if r.len() != width && !(trailing_empty && r.len() == width + 1) {
            ragged += 1;
        }
        r.resize(width, String::new());
    }
    let first_is_data = rows[0].iter().filter(|c| !c.is_empty()).all(|c| is_number(c)) && rows[0].iter().any(|c| !c.is_empty());
    let (headers, headers_invented) = if first_is_data {
        ((1..=width).map(|i| format!("col{i}")).collect(), true)
    } else {
        (rows.remove(0), false)
    };
    // A units row: no numbers in it, and at least one cell is a unit we know.
    let mut units_row = None;
    if !headers_invented && rows.len() > 1 {
        let r = &rows[0];
        let known = r.iter().filter(|c| crate::infer::canonical_unit(c).is_some()).count();
        let numeric = r.iter().filter(|c| is_number(c)).count();
        let next_numeric = rows[1].iter().filter(|c| is_number(c)).count();
        if known > 0 && numeric == 0 && next_numeric > 0 {
            units_row = Some(rows.remove(0));
        }
    }
    let decimal_comma = delimiter == ';' && {
        let cells = rows.iter().take(200).flatten().filter(|c| !c.is_empty());
        let (mut comma, mut dot) = (0, 0);
        for c in cells {
            if number(c, true).is_some() && c.contains(',') {
                comma += 1;
            } else if c.contains('.') && is_number(c) {
                dot += 1;
            }
        }
        comma > 0 && dot == 0
    };
    Ok(Table {
        delimiter,
        headers,
        headers_invented,
        units_row,
        rows,
        comments,
        ragged,
        decimal_comma,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spreadsheet_sep_line_and_a_footer_are_not_data() {
        let t = parse("sep=,\nRSSI,uid,timeMPU\n-40,7,100\n-41,7,200\n-42,7,300\nSESSION_UPLOADED\n").unwrap();
        assert_eq!(t.headers, ["RSSI", "uid", "timeMPU"]);
        assert_eq!((t.rows.len(), t.comments, t.ragged), (3, 2, 0));
        // sep= names the delimiter even when the header would sniff as something else.
        let t = parse("sep=;\na,b;c\n1,5;2\n").unwrap();
        assert_eq!(t.headers, ["a,b", "c"]);
    }

    #[test]
    fn plain_comma_file() {
        let t = parse("t,a,b\n0,1,2\n1,3,4\n").unwrap();
        assert_eq!(t.headers, ["t", "a", "b"]);
        assert_eq!(t.rows.len(), 2);
        assert_eq!((t.delimiter, t.ragged, t.comments), (',', 0, 0));
    }

    #[test]
    fn bom_crlf_comments_quotes_and_ragged_rows() {
        let text = "\u{feff}# logged by rig 2\r\n\"time, s\";\"P tank [bar]\";note\r\n0,0;1,5;\"said \"\"go\"\"\"\r\n# mid-file comment\r\n0,1;1,6\r\n\r\n0,2;1,7;x;extra\r\n";
        let t = parse(text).unwrap();
        assert_eq!(t.delimiter, ';');
        assert_eq!(t.headers, ["time, s", "P tank [bar]", "note"]);
        assert_eq!(t.comments, 2);
        assert_eq!(t.rows.len(), 3);
        assert_eq!(t.rows[0][2], "said \"go\"");
        assert_eq!(t.rows[1][2], "");
        assert_eq!(t.ragged, 2);
        assert!(t.decimal_comma);
        assert_eq!(number(&t.rows[0][1], t.decimal_comma), Some(1.5));
    }

    #[test]
    fn tab_file_with_units_row_and_trailing_delimiter() {
        let t = parse("t\tpc\ttemp\t\ns\tpsi\tdegC\t\n0\t10\t20\t\n1\t11\t21\t\n").unwrap();
        assert_eq!(t.delimiter, '\t');
        assert_eq!(t.headers, ["t", "pc", "temp"]);
        assert_eq!(t.units_row.as_deref(), Some(&["s".to_string(), "psi".into(), "degC".into()][..]));
        assert_eq!((t.rows.len(), t.ragged), (2, 0));
    }

    #[test]
    fn no_header_row() {
        let t = parse("0,1.5,2\n1,1.6,3\n").unwrap();
        assert!(t.headers_invented);
        assert_eq!(t.headers, ["col1", "col2", "col3"]);
        assert_eq!(t.rows.len(), 2);
    }

    #[test]
    fn empty_and_missing() {
        assert!(parse("").is_err());
        assert!(parse("# only a comment\n").is_err());
        assert!(is_missing(" NaN ") && is_missing("") && !is_missing("0"));
        assert_eq!(number("0x1F", false), Some(31.0));
        assert_eq!(number("inf", false), None);
    }
}
