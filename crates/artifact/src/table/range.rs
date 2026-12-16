//! Cells of a sheet named by letter and number, as a spreadsheet names them:
//! `B7`, `B2:D10`, `C:C`, `B:D`, `3:3`, `2:5`. Positions in the sheet's own
//! order: its columns in their saved order, its rows in its own.

use std::{fmt, str::FromStr};

/// A block of a sheet's cells. Both runs are counted from 0 and include
/// both ends; a run that is `None` spans the whole sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub columns: Option<(u32, u32)>,
    pub rows: Option<(u32, u32)>,
}

impl Range {
    /// The letters the column at `index`, from 0, goes by: `A` to `Z`, then
    /// `AA`, `AB` and on.
    pub fn letter(index: u32) -> String {
        let mut name = Vec::new();
        let mut n = u64::from(index) + 1;
        while n > 0 {
            n -= 1;
            name.push(b'A' + (n % 26) as u8);
            n /= 26;
        }
        name.reverse();
        String::from_utf8(name).unwrap_or_default()
    }

    /// The column index `letters` name, either case.
    fn column(letters: &str) -> Option<u32> {
        if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        letters
            .bytes()
            .try_fold(0u64, |n, b| {
                let next = n * 26 + u64::from(b.to_ascii_uppercase() - b'A') + 1;
                (next <= u64::from(u32::MAX)).then_some(next)
            })
            .map(|n| (n - 1) as u32)
    }

    /// One end of a range: its column, its row, or both.
    fn end(text: &str) -> Option<(Option<u32>, Option<u32>)> {
        let split = text
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(text.len());
        let (letters, digits) = text.split_at(split);
        let column = match letters.is_empty() {
            true => None,
            false => Some(Self::column(letters)?),
        };
        let row = match digits.is_empty() {
            true => None,
            false if digits.starts_with('0') => return None,
            false => Some(digits.parse::<u32>().ok()? - 1),
        };
        (column.is_some() || row.is_some()).then_some((column, row))
    }
}

/// Why text is not a range.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0} is not a range: write a cell as B7, a block as B2:D10, columns as C:C or rows as 3:5")]
pub struct NotARange(pub String);

impl FromStr for Range {
    type Err = NotARange;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let refuse = || NotARange(text.to_owned());
        let order = |a: u32, b: u32| (a.min(b), a.max(b));
        let (first, last) = match text.trim().split_once(':') {
            Some((first, last)) => (
                Self::end(first).ok_or_else(refuse)?,
                Self::end(last).ok_or_else(refuse)?,
            ),
            None => match Self::end(text.trim()).ok_or_else(refuse)? {
                cell @ (Some(_), Some(_)) => (cell, cell),
                _ => return Err(refuse()),
            },
        };
        match (first, last) {
            ((Some(a), Some(r)), (Some(b), Some(s))) => Ok(Self {
                columns: Some(order(a, b)),
                rows: Some(order(r, s)),
            }),
            ((Some(a), None), (Some(b), None)) => Ok(Self {
                columns: Some(order(a, b)),
                rows: None,
            }),
            ((None, Some(r)), (None, Some(s))) => Ok(Self {
                columns: None,
                rows: Some(order(r, s)),
            }),
            _ => Err(refuse()),
        }
    }
}

/// Written as [`FromStr`] reads it, a single cell as one.
impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.columns, self.rows) {
            (Some((a, b)), Some((r, s))) if a == b && r == s => {
                write!(f, "{}{}", Self::letter(a), r + 1)
            }
            (Some((a, b)), Some((r, s))) => write!(
                f,
                "{}{}:{}{}",
                Self::letter(a),
                r + 1,
                Self::letter(b),
                s + 1
            ),
            (Some((a, b)), None) => write!(f, "{}:{}", Self::letter(a), Self::letter(b)),
            (None, Some((r, s))) => write!(f, "{}:{}", r + 1, s + 1),
            (None, None) => Ok(()),
        }
    }
}
