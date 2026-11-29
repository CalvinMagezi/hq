//! Whether a file name is exactly what a scheduled backup is called. A copy of the rule in
//! `hq-backup`, kept here so this crate does not link `hq-backup` (and through it the database and
//! core crates, which reach an HTTP client). `tests/backup_name.rs` checks the two agree.

const PREFIX: &str = "hq-backup-";
const SUFFIX: &str = ".hqbak";

fn days_in(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub(crate) fn is_backup_name(name: &str) -> bool {
    let Some(stamp) = name
        .strip_prefix(PREFIX)
        .and_then(|n| n.strip_suffix(SUFFIX))
    else {
        return false;
    };
    // YYYYMMDDTHHMMSSZ
    let b = stamp.as_bytes();
    if b.len() != 16 || b[8] != b'T' || b[15] != b'Z' {
        return false;
    }
    let field = |from: usize, to: usize| -> Option<u32> {
        b[from..to].iter().try_fold(0u32, |n, d| {
            d.is_ascii_digit().then(|| n * 10 + u32::from(d - b'0'))
        })
    };
    let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(s)) = (
        field(0, 4),
        field(4, 6),
        field(6, 8),
        field(9, 11),
        field(11, 13),
        field(13, 15),
    ) else {
        return false;
    };
    (1..=12).contains(&mo) && (1..=days_in(y, mo)).contains(&d) && h < 24 && mi < 60 && s < 61
}
