//! `new Date().toISOString().slice(0, 10)`: today's date in UTC, the only clock the changelog path reads.
//!
//! [`utc_date`] is pure, so it is tested against fixed instants and against a table the corpus takes from Node;
//! [`today`] only reads the clock.

use std::time::{SystemTime, UNIX_EPOCH};

use super::HandOver;

/// `YYYY-MM-DD` of the UTC day that contains `unix_seconds`. `toISOString` writes a year outside `0..=9999` with a sign
/// and six digits, which this does not: handed over.
pub(crate) fn utc_date(unix_seconds: i64) -> Result<String, HandOver> {
    let days = unix_seconds.div_euclid(86_400);

    // Civil date from a day count (proleptic Gregorian), counting from 0000-03-01 so the leap day ends the year.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    if !(0..=9_999).contains(&year) {
        return Err(HandOver::Date);
    }

    Ok(format!("{year:04}-{month:02}-{day:02}"))
}

/// Today's UTC date from the clock. A clock before 1970 is handed over.
pub(crate) fn today() -> Result<String, HandOver> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| HandOver::Date)?;

    utc_date(i64::try_from(elapsed.as_secs()).map_err(|_| HandOver::Date)?)
}
