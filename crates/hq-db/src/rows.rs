//! Collecting a query's rows without hiding a read that failed.

use rusqlite::{Error, Result};

/// Adds [`readable`](RowsExt::readable) to the rows of a query.
pub trait RowsExt<T> {
    /// The rows, or the error that stopped the read. A single row holding a value of the wrong
    /// type is logged and left out, so one bad row never blanks a whole list. Keeping only the
    /// rows that came back fine would also hide a read that stopped half way, and a short list
    /// then passes for the full one.
    fn readable(self) -> Result<Vec<T>>;
}

impl<T, I: Iterator<Item = Result<T>>> RowsExt<T> for I {
    fn readable(self) -> Result<Vec<T>> {
        let mut out = Vec::new();
        for row in self {
            match row {
                Ok(value) => out.push(value),
                Err(
                    e @ (Error::FromSqlConversionFailure(..)
                    | Error::InvalidColumnType(..)
                    | Error::IntegralValueOutOfRange(..)
                    | Error::Utf8Error(..)),
                ) => tracing::warn!("left out a row that cannot be read: {e}"),
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn numbers(conn: &Connection, sql: &str) -> Result<Vec<i64>> {
        conn.prepare(sql)?.query_map([], |r| r.get(0))?.readable()
    }

    #[test]
    fn one_bad_row_is_left_out_and_a_read_that_stops_is_an_error() {
        let conn = Connection::open_in_memory().unwrap();
        let mixed = "SELECT 1 UNION ALL SELECT 'x' UNION ALL SELECT 3";
        assert_eq!(numbers(&conn, mixed).unwrap(), [1, 3]);
        // abs() of the smallest integer fails while the rows are being read.
        let stops = "SELECT 1 UNION ALL SELECT abs(-9223372036854775807 - 1)";
        assert!(numbers(&conn, stops).is_err());
    }
}
