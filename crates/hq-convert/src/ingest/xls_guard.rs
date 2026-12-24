//! Looks through an old `.xls` before calamine opens it, for the same reason as `sheet_guard`: a
//! panic in the reader ends the whole of HQ. calamine 0.40 checks the length of every record it
//! reads but two: the list of merged cells, whose count it takes from the file, and the table of
//! shared text, where an entry can end before the sizes it says it has.

use std::io::{Cursor, Read};

const BOUND_SHEET: u16 = 0x0085;
const MERGE_CELLS: u16 = 0x00E5;
const SHARED_TEXT: u16 = 0x00FC;
const CONTINUE: u16 = 0x003C;
const BOF: u16 = 0x0809;
const EOF: u16 = 0x000A;

/// Whether calamine can read this file's merged cells and shared text without running off their
/// end. A file that is not a workbook passes: calamine refuses it in its own words.
pub(super) fn is_whole(bytes: &[u8]) -> bool {
    let Ok(mut file) = cfb::CompoundFile::open(Cursor::new(bytes)) else {
        return true;
    };
    let mut book = Vec::new();
    // The names calamine looks for, in its order.
    let read = match file.open_stream("Workbook") {
        Ok(mut s) => s.read_to_end(&mut book),
        Err(_) => match file.open_stream("Book") {
            Ok(mut s) => s.read_to_end(&mut book),
            Err(_) => return true,
        },
    };
    read.is_err() || stream_fits(&book)
}

fn stream_fits(book: &[u8]) -> bool {
    shared_text_fits(book) && merges_fit(book)
}

fn merges_fit(book: &[u8]) -> bool {
    let sheets = records(book)
        .filter(|(kind, _)| *kind == BOUND_SHEET)
        .filter_map(|(_, data)| data.first_chunk::<4>());
    sheets
        .filter_map(|at| book.get(u32::from_le_bytes(*at) as usize..))
        .all(|sheet| {
            records(sheet)
                .filter(|(kind, _)| *kind == MERGE_CELLS)
                .all(|(_, data)| {
                    data.first_chunk::<2>()
                        .is_some_and(|n| data.len() >= 2 + 8 * usize::from(u16::from_le_bytes(*n)))
                })
        })
}

fn shared_text_fits(book: &[u8]) -> bool {
    let mut parts = records(book).peekable();
    while let Some((kind, data)) = parts.next() {
        if kind != SHARED_TEXT {
            continue;
        }
        let mut table = Table { data, rest: vec![] };
        while let Some((_, more)) = parts.next_if(|(kind, _)| *kind == CONTINUE) {
            table.rest.push(more);
        }
        table.rest.reverse();
        // The two counts at the start.
        table.data = table.data.get(8..).unwrap_or_default();
        while !table.data.is_empty() || table.next_part() {
            match table.skip_entry() {
                Entry::Whole => {}
                Entry::Refused => break,
                Entry::CutShort => return false,
            }
        }
    }
    true
}

/// How one entry of the shared text ends.
enum Entry {
    Whole,
    /// calamine finds this fault itself and gives the file back as an error.
    Refused,
    /// calamine would read past the end here.
    CutShort,
}

/// The shared text: one record and the ones that carry it on, the next of them last.
struct Table<'a> {
    data: &'a [u8],
    rest: Vec<&'a [u8]>,
}

impl Table<'_> {
    fn next_part(&mut self) -> bool {
        let next = self.rest.pop();
        self.data = next.unwrap_or(self.data);
        next.is_some()
    }

    /// Steps over one entry (MS-XLS 2.5.293) the way calamine does: its length in characters, its
    /// flags, the sizes of its formatting and phonetic parts when it has them, then its text.
    fn skip_entry(&mut self) -> Entry {
        if self.data.is_empty() {
            return Entry::Whole;
        }
        let Some(([low, high, flags], after)) = self.data.split_first_chunk::<3>() else {
            return Entry::Refused;
        };
        self.data = after;
        let mut letters = usize::from(u16::from_le_bytes([*low, *high]));
        let mut extra = 0usize;
        if flags & 0x8 != 0 {
            let Some((runs, after)) = self.data.split_first_chunk::<2>() else {
                return Entry::CutShort;
            };
            extra += 4 * usize::from(u16::from_le_bytes(*runs));
            self.data = after;
        }
        if flags & 0x4 != 0 {
            let Some((size, after)) = self.data.split_first_chunk::<4>() else {
                return Entry::CutShort;
            };
            extra = extra.saturating_add(u32::from_le_bytes(*size) as usize);
            self.data = after;
        }
        let mut width = 1 + usize::from(flags & 1);
        while letters > 0 {
            let here = letters.min(self.data.len() / width);
            self.data = &self.data[here * width..];
            letters -= here;
            if letters > 0 {
                if !self.next_part() {
                    return Entry::Refused;
                }
                // Text carried on says again how wide its characters are.
                let Some((flags, after)) = self.data.split_first() else {
                    return Entry::CutShort;
                };
                width = 1 + usize::from(flags & 1);
                self.data = after;
            }
        }
        while extra > 0 {
            if self.data.is_empty() && !self.next_part() {
                return Entry::Refused;
            }
            let here = extra.min(self.data.len());
            self.data = &self.data[here..];
            extra -= here;
        }
        Entry::Whole
    }
}

/// The records from the start of `stream` to the end of the part that begins there: each has a
/// kind, a length and that many bytes. A part may hold others, such as a chart.
fn records(stream: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    let mut rest = stream;
    let mut open = 0usize;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let (head, after) = rest.split_first_chunk::<4>()?;
        let kind = u16::from_le_bytes([head[0], head[1]]);
        let (data, after) =
            after.split_at_checked(usize::from(u16::from_le_bytes([head[2], head[3]])))?;
        rest = after;
        match kind {
            BOF => open += 1,
            EOF if open <= 1 => done = true,
            EOF => open -= 1,
            _ => {}
        }
        Some((kind, data))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: u16, data: &[u8]) -> Vec<u8> {
        let len = u16::try_from(data.len()).unwrap();
        [&kind.to_le_bytes(), &len.to_le_bytes(), data].concat()
    }

    /// A book of one sheet with these merged cells, after a chart inside the sheet.
    fn book(merges: &[u8]) -> Vec<u8> {
        let sheet_at = |at: u32| record(BOUND_SHEET, &[&at.to_le_bytes()[..], b"\0\0"].concat());
        let globals = |at| [record(BOF, &[]), sheet_at(at), record(EOF, &[])].concat();
        let at = u32::try_from(globals(0).len()).unwrap();
        let chart = [record(BOF, &[]), record(EOF, &[])].concat();
        let sheet = [
            record(BOF, &[]),
            chart,
            record(MERGE_CELLS, merges),
            record(EOF, &[]),
        ];
        [globals(at), sheet.concat()].concat()
    }

    #[test]
    fn a_list_shorter_than_it_says_is_found() {
        assert!(stream_fits(&book(&[0, 0])));
        assert!(stream_fits(&book(&[1, 0, 0, 0, 1, 0, 0, 0, 1, 0])));
        assert!(!stream_fits(&book(&[2, 0, 0, 0, 1, 0, 0, 0, 1, 0])));
        assert!(!stream_fits(&book(&[1, 0])));
        assert!(!stream_fits(&book(&[])));
        // Cut anywhere, the scan still ends.
        let whole = book(&[0, 0]);
        for end in 0..whole.len() {
            stream_fits(&whole[..end]);
        }
    }

    #[test]
    fn shared_text_that_ends_inside_an_entry_is_found() {
        let table = |entries: &[u8], more: &[&[u8]]| {
            let mut book = record(BOF, &[]);
            book.extend(record(SHARED_TEXT, &[&[0; 8], entries].concat()));
            for part in more {
                book.extend(record(CONTINUE, part));
            }
            book.extend(record(EOF, &[]));
            shared_text_fits(&book)
        };
        assert!(table(b"\x02\0\0hi\x01\0\x01h\0", &[]));
        // The text runs on, one byte a character first and then two.
        assert!(table(b"\x03\0\0h", &[b"\x01i\0j\0", b"\x01\0\0k"]));
        // Formatting and phonetic parts, whole and then cut in their sizes.
        assert!(table(b"\x01\0\x0Ch\0\0\0\0\0h", &[]));
        assert!(!table(b"\x01\0\x08h", &[]));
        assert!(!table(b"\x01\0\x04h\0\0", &[]));
        assert!(!table(b"\x01\0\x0C\0\0h", &[]));
        // The part that should carry the text on is empty.
        assert!(!table(b"\x03\0\0h", &[b"", b"\0hi"]));
        // Cut anywhere else, calamine says so itself.
        assert!(table(b"\x03\0\0h", &[]));
        assert!(table(b"\x03\0", &[]));
        assert!(table(b"\x01\0\x04\xFF\xFF\xFF\xFFh", &[]));
    }

    #[test]
    fn a_real_workbook_passes_and_a_damaged_one_is_refused_before_it_is_read() {
        use crate::ingest::package::Limits;
        use crate::ingest::sheet;
        use crate::ingest::sniff::Kind;
        use std::io::{Seek, SeekFrom, Write};

        let good = include_bytes!("../../tests/fixtures/corpus/tracker.xls").to_vec();
        assert!(is_whole(&good) && is_whole(b"not a workbook"));
        let mut file = cfb::CompoundFile::open(Cursor::new(good)).unwrap();
        let mut book = Vec::new();
        let mut stream = file.open_stream("Workbook").unwrap();
        stream.read_to_end(&mut book).unwrap();
        // The first record of the first sheet after its opening one becomes a list of merged cells
        // that claims 65,535 of them.
        let mut globals = records(&book).filter(|(kind, _)| *kind == BOUND_SHEET);
        let at = u32::from_le_bytes(*globals.next().unwrap().1.first_chunk().unwrap()) as usize;
        let at = at + 4 + records(&book[at..]).next().unwrap().1.len();
        stream.seek(SeekFrom::Start(at as u64)).unwrap();
        stream.write_all(&MERGE_CELLS.to_le_bytes()).unwrap();
        stream.seek(SeekFrom::Current(2)).unwrap();
        stream.write_all(&[0xFF, 0xFF]).unwrap();
        stream.flush().unwrap();
        drop(stream);
        let damaged = file.into_inner().into_inner();
        let refused = sheet::read(&damaged, Kind::Xls, 10, &Limits::default());
        let Err(crate::types::ConvertError::InboundFailed(why)) = refused else {
            panic!("it was read");
        };
        assert!(why.contains("damaged"), "{why}");
    }
}
