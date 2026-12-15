use serde::Serialize;

const MAX_SECONDS: i128 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Rate {
    pub numerator: u32,
    pub denominator: u32,
}

impl Rate {
    pub(super) fn read(raw: [u8; 8]) -> Result<Self, String> {
        let numerator = i32::from_le_bytes(raw[..4].try_into().expect("rate numerator"));
        let denominator = i32::from_le_bytes(raw[4..].try_into().expect("rate denominator"));
        if !(1..=1_000_000).contains(&numerator) || !(1..=1_000_000).contains(&denominator) {
            return Err("AAF edit rate must be a positive bounded rational".into());
        }
        let divisor = gcd(i128::from(numerator), i128::from(denominator)) as u32;
        Ok(Self {
            numerator: numerator as u32 / divisor,
            denominator: denominator as u32 / divisor,
        })
    }

    pub(super) fn integer(value: u32) -> Self {
        Self {
            numerator: value,
            denominator: 1,
        }
    }

    pub(super) fn as_float(self) -> f64 {
        f64::from(self.numerator) / f64::from(self.denominator)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Time {
    numerator: i64,
    denominator: i64,
}

impl Time {
    pub(super) const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };

    pub(super) fn units(units: i64, rate: Rate) -> Result<Self, String> {
        Self::new(
            i128::from(units) * i128::from(rate.denominator),
            i128::from(rate.numerator),
        )
    }

    fn new(numerator: i128, denominator: i128) -> Result<Self, String> {
        if numerator < 0
            || denominator <= 0
            || numerator / denominator > MAX_SECONDS
            || numerator / denominator == MAX_SECONDS && numerator % denominator != 0
        {
            return Err("AAF range requires nonnegative timing within 24 hours".into());
        }
        let divisor = gcd(numerator, denominator);
        let n = i64::try_from(numerator / divisor)
            .map_err(|_| "AAF time numerator exceeds its rational limit")?;
        let d = i64::try_from(denominator / divisor)
            .map_err(|_| "AAF time denominator exceeds its rational limit")?;
        Ok(Self {
            numerator: n,
            denominator: d,
        })
    }

    pub(super) fn add(self, other: Self) -> Result<Self, String> {
        let (n, d) = self.cross(other);
        Self::new(
            n + d,
            i128::from(self.denominator) * i128::from(other.denominator),
        )
    }

    pub(super) fn subtract(self, other: Self) -> Result<Self, String> {
        let (a, b) = self.cross(other);
        Self::new(
            a - b,
            i128::from(self.denominator) * i128::from(other.denominator),
        )
    }

    pub(super) fn compare(self, other: Self) -> std::cmp::Ordering {
        let (left, right) = self.cross(other);
        left.cmp(&right)
    }

    pub(super) fn ceil(self, rate: Rate) -> Result<u32, String> {
        let numerator = i128::from(self.numerator) * i128::from(rate.numerator);
        let denominator = i128::from(self.denominator) * i128::from(rate.denominator);
        u32::try_from((numerator + denominator - 1) / denominator)
            .map_err(|_| "AAF time does not fit the native frame range".into())
    }

    pub(super) fn rounded(self, rate: Rate) -> Result<(u32, bool), String> {
        let numerator = i128::from(self.numerator) * i128::from(rate.numerator);
        let denominator = i128::from(self.denominator) * i128::from(rate.denominator);
        let value = u32::try_from((numerator + denominator / 2) / denominator)
            .map_err(|_| "AAF time does not fit the native frame range")?;
        Ok((value, numerator % denominator != 0))
    }

    fn cross(self, other: Self) -> (i128, i128) {
        (
            i128::from(self.numerator) * i128::from(other.denominator),
            i128::from(other.numerator) * i128::from(self.denominator),
        )
    }
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
