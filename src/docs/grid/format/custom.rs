//! Deterministic subset of Excel number formats and its 1900 serial calendar.
use super::{GRID_MAX_DECIMALS, decimal_digits};

pub(super) const MAX_CODE_UNITS: usize = 255;

pub(super) fn validate_code(code: &str) -> Result<(), String> {
    if code.is_empty()
        || code.encode_utf16().count() > MAX_CODE_UNITS
        || code
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{fffe}' | '\u{ffff}'))
    {
        return Err(
            "number format code must contain 1 to 255 UTF-16 units without control characters"
                .into(),
        );
    }
    Ok(())
}

pub(super) enum Pattern<'a> {
    Decimal {
        width: usize,
        group: bool,
        precision: u8,
        mandatory: usize,
    },
    Calendar {
        date: Option<&'a str>,
        time: Option<Clock>,
    },
}

pub(super) struct Clock {
    padded_hours: bool,
    seconds: bool,
    meridiem: bool,
}

impl Clock {
    fn parse(code: &str) -> Option<Self> {
        let has_meridiem = code
            .get(code.len().saturating_sub(6)..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(" am/pm"));
        let time = if has_meridiem {
            &code[..code.len() - 6]
        } else {
            code
        };
        let (hour, rest) = time.split_once(':')?;
        if !matches!(hour, "h" | "hh") || !matches!(rest, "mm" | "mm:ss") {
            return None;
        }
        Some(Self {
            padded_hours: hour == "hh",
            seconds: rest == "mm:ss",
            meridiem: has_meridiem,
        })
    }

    fn display(&self, seconds: u32) -> String {
        let hour = seconds / 3600;
        let minute = seconds / 60 % 60;
        let shown_hour = if self.meridiem {
            (hour + 11) % 12 + 1
        } else {
            hour
        };
        let width = if self.padded_hours { 2 } else { 1 };
        let mut output = format!("{shown_hour:0width$}:{minute:02}");
        if self.seconds {
            use std::fmt::Write;
            write!(&mut output, ":{:02}", seconds % 60).unwrap();
        }
        if self.meridiem {
            output.push_str(if hour < 12 { " AM" } else { " PM" });
        }
        output
    }
}

impl<'a> Pattern<'a> {
    pub(super) fn parse(code: &'a str) -> Option<Self> {
        if code.is_empty() || code.len() > MAX_CODE_UNITS || !code.is_ascii() {
            return None;
        }
        if let Some(time) = Clock::parse(code) {
            return Some(Self::Calendar {
                date: None,
                time: Some(time),
            });
        }
        let (date, clock) = match code.split_once(' ') {
            Some((date, time)) => (date, Some(Clock::parse(time)?)),
            None => (code, None),
        };
        if matches!(
            date,
            "yyyy-mm-dd"
                | "yyyy/mm/dd"
                | "m/d/yy"
                | "mm/dd/yy"
                | "m/d/yyyy"
                | "mm/dd/yyyy"
                | "d/m/yy"
                | "dd/mm/yy"
                | "d/m/yyyy"
                | "dd/mm/yyyy"
                | "d-mmm-yy"
                | "d-mmm"
                | "mmm-yy"
        ) {
            return Some(Self::Calendar {
                date: Some(date),
                time: clock,
            });
        }
        let (integer, fraction) = code
            .split_once('.')
            .map_or((code, None), |(left, right)| (left, Some(right)));
        let group = integer == "#,##0";
        if !group && (!(1..=24).contains(&integer.len()) || !integer.bytes().all(|b| b == b'0')) {
            return None;
        }
        let fraction = fraction.unwrap_or_default();
        let mandatory = fraction.bytes().take_while(|&b| b == b'0').count();
        if code.contains('.') && fraction.is_empty()
            || fraction.len() > usize::from(GRID_MAX_DECIMALS)
            || !fraction[mandatory..].bytes().all(|b| b == b'#')
        {
            return None;
        }
        Some(Self::Decimal {
            width: if group { 1 } else { integer.len() },
            group,
            precision: fraction.len() as u8,
            mandatory,
        })
    }

    pub(super) fn display(&self, value: f64) -> Option<String> {
        match self {
            Self::Decimal {
                width,
                group,
                precision,
                mandatory,
            } => {
                let (digits, integer) = decimal_digits(value, 0, *precision)?;
                let start = digits[..integer]
                    .iter()
                    .position(|&digit| digit != b'0')
                    .unwrap_or(integer - 1);
                let existing = integer - start;
                let mut output = String::new();
                if value < 0.0 && digits.iter().any(|&digit| digit != b'0') {
                    output.push('-');
                }
                output.extend(std::iter::repeat_n('0', width.saturating_sub(existing)));
                for (offset, &digit) in digits[start..integer].iter().enumerate() {
                    if *group && offset > 0 && (existing - offset).is_multiple_of(3) {
                        output.push(',');
                    }
                    output.push(char::from(digit));
                }
                if *precision != 0 {
                    output.push('.');
                    let fraction = &digits[integer..];
                    let used = fraction
                        .iter()
                        .rposition(|&digit| digit != b'0')
                        .map_or(0, |index| index + 1);
                    output.extend(
                        fraction[..used.max(*mandatory)]
                            .iter()
                            .copied()
                            .map(char::from),
                    );
                }
                Some(output)
            }
            Self::Calendar { date, time } => {
                if !value.is_finite() || !(0.0..2_958_466.0).contains(&value) {
                    return None;
                }
                // Round to the nearest clock second before extracting calendar or clock fields.
                let seconds = (value * 86_400.0).round() as u64;
                let serial = (seconds / 86_400) as u32;
                let clock = time
                    .as_ref()
                    .map(|clock| clock.display((seconds % 86_400) as u32));
                match (date, clock) {
                    (Some(code), Some(clock)) => {
                        Some(format!("{} {clock}", date_display(serial, code)?))
                    }
                    (Some(code), None) => date_display(serial, code),
                    (None, clock) => clock,
                }
            }
        }
    }
}

fn leap(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn days_before_year(year: u32) -> u32 {
    let n = year - 1;
    365 * n + n / 4 - n / 100 + n / 400
}

fn serial_date(serial: u32) -> Option<(u32, u32, u32)> {
    match serial {
        0 => return Some((1900, 1, 0)),
        60 => return Some((1900, 2, 29)),
        1..=2_958_465 => {}
        _ => return None,
    }
    let absolute = days_before_year(1900) + serial - if serial < 60 { 1 } else { 2 };
    // A Gregorian-year boundary can be located with at most 14 comparisons.
    let (mut low, mut high) = (1900, 10_000);
    while low + 1 < high {
        let middle = (low + high) / 2;
        if days_before_year(middle) <= absolute {
            low = middle;
        } else {
            high = middle;
        }
    }
    let year = low;
    let mut day = absolute - days_before_year(year);
    for (month, days) in [
        31,
        28 + u32::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ]
    .into_iter()
    .enumerate()
    {
        if day < days {
            return Some((year, month as u32 + 1, day + 1));
        }
        day -= days;
    }
    None
}

fn date_display(serial: u32, code: &str) -> Option<String> {
    let (year, month, day) = serial_date(serial)?;
    let yy = year % 100;
    let short_month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][month as usize - 1];
    Some(match code {
        "yyyy-mm-dd" => format!("{year:04}-{month:02}-{day:02}"),
        "yyyy/mm/dd" => format!("{year:04}/{month:02}/{day:02}"),
        "m/d/yy" => format!("{month}/{day}/{yy:02}"),
        "mm/dd/yy" => format!("{month:02}/{day:02}/{yy:02}"),
        "m/d/yyyy" => format!("{month}/{day}/{year:04}"),
        "mm/dd/yyyy" => format!("{month:02}/{day:02}/{year:04}"),
        "d/m/yy" => format!("{day}/{month}/{yy:02}"),
        "dd/mm/yy" => format!("{day:02}/{month:02}/{yy:02}"),
        "d/m/yyyy" => format!("{day}/{month}/{year:04}"),
        "dd/mm/yyyy" => format!("{day:02}/{month:02}/{year:04}"),
        "d-mmm-yy" => format!("{day}-{short_month}-{yy:02}"),
        "d-mmm" => format!("{day}-{short_month}"),
        "mmm-yy" => format!("{short_month}-{yy:02}"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::Pattern;

    #[test]
    fn preserves_fixed_and_optional_decimal_places_with_half_away_rounding() {
        for (code, value, display) in [
            ("00000", 1.5, "00002"),
            ("00000", -17.0, "-00017"),
            ("000.00", -1.005, "-001.01"),
            ("#,##0.0##", 1234.056, "1,234.056"),
            ("#,##0.0##", 2.0, "2.0"),
            ("0.##", 2.0, "2."),
            ("0.##", 8.345, "8.35"),
        ] {
            assert_eq!(
                Pattern::parse(code).unwrap().display(value).as_deref(),
                Some(display)
            );
        }
    }
}
