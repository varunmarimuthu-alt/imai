// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The CSV files in a pack (written by Python's `csv` module): a header row, then rows; fields
//! may be quoted, with `""` for a quote and line breaks inside quotes.

/// Rows of a CSV, the header first.
pub fn parse(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                any = false;
            }
            _ => field.push(c),
        }
    }
    if any {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// A CSV as maps from header names to values.
pub fn records(text: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut rows = parse(text);
    if rows.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let header = rows.remove(0);
    rows.retain(|r| !(r.len() == 1 && r[0].is_empty()));
    (header, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_commas_quotes_and_breaks() {
        let t = "a,b\r\n1,\"x, \"\"y\"\"\nz\"\n\n2,\n";
        let (h, r) = records(t);
        assert_eq!(h, vec!["a", "b"]);
        assert_eq!(
            r,
            vec![
                vec!["1".to_owned(), "x, \"y\"\nz".to_owned()],
                vec!["2".to_owned(), String::new()]
            ]
        );
    }
}
