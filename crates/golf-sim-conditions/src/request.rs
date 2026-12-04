//! What a round's conditions are generated from. The seed alone gives a whole round; a custom
//! round fixes the date, the tee time or the setup. A round record stores the request, and the
//! same request on the same versions and course revision gives the same round bit for bit.

use golf_sim_base::{Error, Real, variant::Variant};
use golf_sim_course::course::{Course, Season};

use crate::layers::{Field, dict_of, indexed, object, read_key};

indexed! {
    pub enum SetupChoice { Any, Everyday, Tournament, }
}

/// The earliest and latest tee times a request may fix, in seconds after midnight. The latest
/// leaves the round its hours before midnight.
pub const EARLIEST_TEE_S: Real = 5.0 * 3600.0;
pub const LATEST_TEE_S: Real = 16.0 * 3600.0;

#[derive(Clone, Debug, PartialEq)]
pub struct RoundRequest {
    pub seed: i64,
    /// The date. All 0 leaves it to the generator.
    pub year: i64,
    pub month: i64,
    pub day: i64,
    /// Seconds after midnight. Negative leaves the tee time to the generator.
    pub tee_time_s: Real,
    pub setup: SetupChoice,
    /// The fingerprint of the round the request gave, which a round's request carries. A request
    /// with one gives that round or an error. Empty asks for whatever the seed gives.
    pub fingerprint: String,
}

impl RoundRequest {
    pub fn random(seed: i64) -> Self {
        Self {
            seed,
            year: 0,
            month: 0,
            day: 0,
            tee_time_s: -1.0,
            setup: SetupChoice::Any,
            fingerprint: String::new(),
        }
    }

    pub fn on_date(seed: i64, year: i64, month: i64, day: i64, tee_time_s: Real) -> Self {
        Self {
            year,
            month,
            day,
            tee_time_s,
            ..Self::random(seed)
        }
    }

    pub fn has_date(&self) -> bool {
        self.year != 0 || self.month != 0 || self.day != 0
    }

    /// Why the course is closed on the request's date, in a course season, if it is. A season
    /// whose dates do not read leaves the course open, as the reference does.
    fn closed(&self, season: Option<&Season>) -> Option<String> {
        let (year, month, day) = (self.year, self.month, self.day);
        let season = season?;
        let open = season.open.as_deref().unwrap_or("");
        let close = season.close.as_deref().unwrap_or("");
        let first = dates::day_of_text(year, open)?;
        let last = dates::day_of_text(year, close)?;
        let n = dates::day_of_year(year, month, day);
        (n < first || n > last).then(|| {
            format!("the course is closed on {month:02}-{day:02}: its season runs from {open} to {close}")
        })
    }

    /// What stops a round from this request on `course`, in the reference's words. Empty when
    /// it can be generated.
    pub fn problems(&self, course: &Course) -> Vec<String> {
        let mut out = Vec::new();
        if self.has_date() {
            let (year, month, day) = (self.year, self.month, self.day);
            if !dates::is_date(year, month, day) {
                out.push(format!("{year:04}-{month:02}-{day:02} is not a date"));
            } else if let Some(closed) = self.closed(course.data().climate.season.as_ref()) {
                out.push(closed);
            }
        }
        if self.tee_time_s >= 0.0
            && (self.tee_time_s < EARLIEST_TEE_S || self.tee_time_s > LATEST_TEE_S)
        {
            out.push(format!(
                "a tee time of {:.0} s is outside {EARLIEST_TEE_S:.0} s to {LATEST_TEE_S:.0} s after midnight",
                self.tee_time_s
            ));
        }
        out
    }

    /// What the request asks for: everything but the fingerprint. A round's identity holds it.
    pub fn asks(&self) -> Variant {
        object(self.asked())
    }

    fn asked(&self) -> Vec<(&'static str, Variant)> {
        vec![
            ("seed", self.seed.write()),
            ("year", self.year.write()),
            ("month", self.month.write()),
            ("day", self.day.write()),
            ("tee_time_s", self.tee_time_s.write()),
            ("setup", self.setup.write()),
        ]
    }

    /// The stored form: `asks` with the fingerprint after it when there is one.
    pub fn to_variant(&self) -> Variant {
        let mut fields = self.asked();
        if !self.fingerprint.is_empty() {
            fields.push(("fingerprint", self.fingerprint.write()));
        }
        object(fields)
    }

    /// Reads what `to_variant` or the reference wrote.
    pub fn from_variant(value: &Variant, path: &str) -> Result<Self, Error> {
        let dict = dict_of(value, path)?;
        Ok(Self {
            seed: read_key(dict, path, "seed")?,
            year: read_key(dict, path, "year")?,
            month: read_key(dict, path, "month")?,
            day: read_key(dict, path, "day")?,
            tee_time_s: read_key(dict, path, "tee_time_s")?,
            setup: read_key(dict, path, "setup")?,
            fingerprint: match dict.get("fingerprint") {
                Some(value) => String::read(value, &format!("{path}.fingerprint"))?,
                None => String::new(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use golf_sim_course::course::Season;

    use super::RoundRequest;

    fn season(open: &str, close: &str) -> Season {
        Season {
            open: Some(open.into()),
            close: Some(close.into()),
            fall_colour_peak: None,
        }
    }

    #[test]
    fn a_date_outside_the_season_is_closed_in_the_reference_words() {
        let spring = RoundRequest::on_date(1, 2026, 3, 2, -1.0);
        assert_eq!(
            spring.closed(Some(&season("04-15", "11-15"))).as_deref(),
            Some("the course is closed on 03-02: its season runs from 04-15 to 11-15")
        );
        let summer = RoundRequest::on_date(1, 2026, 7, 15, -1.0);
        assert_eq!(summer.closed(Some(&season("04-15", "11-15"))), None);
        assert_eq!(spring.closed(Some(&season("spring", "11-15"))), None);
        assert_eq!(spring.closed(None), None);
    }
}

/// Dates of the proleptic Gregorian calendar, as the reference counts them.
mod dates {
    const MONTH_DAYS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

    fn is_leap(year: i64) -> bool {
        (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
    }

    fn days_in_month(year: i64, month: i64) -> i64 {
        if month == 2 && is_leap(year) {
            29
        } else {
            usize::try_from(month - 1)
                .ok()
                .and_then(|index| MONTH_DAYS.get(index))
                .copied()
                .unwrap_or(0)
        }
    }

    pub(super) fn is_date(year: i64, month: i64, day: i64) -> bool {
        year >= 1 && (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month)
    }

    pub(super) fn day_of_year(year: i64, month: i64, day: i64) -> i64 {
        day + (1..month).map(|m| days_in_month(year, m)).sum::<i64>()
    }

    /// The day of the year of a "MM-DD" text in `year`, or None when it is not a date.
    pub(super) fn day_of_text(year: i64, text: &str) -> Option<i64> {
        let (month, day) = text.split_once('-')?;
        let (month, day) = (month.parse().ok()?, day.parse().ok()?);
        is_date(year, month, day).then(|| day_of_year(year, month, day))
    }
}
