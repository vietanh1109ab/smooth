//! Vietnamese lunar dates. A month starts on the civil day of the new moon in UTC+7.
use crate::date::Date;

const UNIX: i64 = 2_440_588;
const EPOCH: f64 = 2_415_021.076_998_695;
const MONTH: f64 = 29.530_588_853;
const ZONE: f64 = 7.0 / 24.0;

fn sin(degrees: f64) -> f64 {
    degrees.to_radians().sin()
}

/// Julian day of the kth new moon from January 1900.
fn new_moon(k: i64) -> i64 {
    let k = k as f64;
    let t = k / 1236.85;
    let (t2, t3) = (t * t, t * t * t);
    let j = 2_415_020.759_33 + 29.53058868 * k + 0.0001178 * t2 - 0.000000155 * t3 + 0.00033 * sin(166.56 + 132.87 * t - 0.009173 * t2);
    let m = 359.2242 + 29.10535608 * k - 0.0000333 * t2 - 0.00000347 * t3;
    let p = 306.0253 + 385.81691806 * k + 0.0107306 * t2 + 0.00001236 * t3;
    let f = 21.2964 + 390.67050646 * k - 0.0016528 * t2 - 0.00000239 * t3;
    let correction =
        (0.1734 - 0.000393 * t) * sin(m) + 0.0021 * sin(2.0 * m) - 0.4068 * sin(p) + 0.0161 * sin(2.0 * p) - 0.0004 * sin(3.0 * p) + 0.0104 * sin(2.0 * f) - 0.0051 * sin(m + p) - 0.0074 * sin(m - p)
            + 0.0004 * sin(2.0 * f + m)
            - 0.0004 * sin(2.0 * f - m)
            - 0.0006 * sin(2.0 * f + p)
            + 0.0010 * sin(2.0 * f - p)
            + 0.0005 * sin(2.0 * p + m);
    let dt = -0.000278 + 0.000265 * t + 0.000262 * t2;
    (j + correction - dt + 0.5 + ZONE).floor() as i64
}

/// Which 30-degree sector the sun is in at local midnight.
fn sector(j: i64) -> u8 {
    let t = (j as f64 - 2_451_545.5 - ZONE) / 36525.0;
    let m = 357.52910 + 35999.05030 * t - 0.0001559 * t * t;
    let longitude = 280.46645 + 36000.76983 * t + 0.0003032 * t * t + (1.9146 - 0.004817 * t) * sin(m) + 0.019993 * sin(2.0 * m) + 0.00029 * sin(3.0 * m);
    (longitude.rem_euclid(360.0) / 30.0) as u8
}

/// Month 11 contains the winter solstice.
fn month_11(year: i32) -> i64 {
    let end = Date::new(year, 12, 31).days() + UNIX;
    let k = ((end - 2_415_021) as f64 / MONTH).floor() as i64;
    let start = new_moon(k);
    if sector(start) >= 9 {
        new_moon(k - 1)
    } else {
        start
    }
}

fn lunation(start: i64) -> i64 {
    ((start as f64 - EPOCH) / MONTH).round() as i64
}

/// In a 13-month year the first month without a sector change repeats the previous number.
fn leap_offset(a: i64, b: i64) -> Option<i64> {
    if b - a <= 365 {
        return None;
    }
    let k = lunation(a);
    let mut last = sector(new_moon(k + 1));
    (1..=13).find(|i| {
        let next = sector(new_moon(k + i + 1));
        std::mem::replace(&mut last, next) == next
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lunar {
    pub day: u8,
    pub month: u8,
    pub year: i32,
    pub leap: bool,
    last: bool,
}

pub fn lunar(date: Date) -> Lunar {
    let j = date.days() + UNIX;
    // The estimate can be on either side of the new moon, also before the epoch.
    let mut k = ((j as f64 - EPOCH) / MONTH).floor() as i64;
    if new_moon(k + 1) <= j {
        k += 1;
    } else if new_moon(k) > j {
        k -= 1;
    }
    let start = new_moon(k);
    let anchor = month_11(date.y);
    let (a, b, mut year) = if anchor >= start { (month_11(date.y - 1), anchor, date.y) } else { (anchor, month_11(date.y + 1), date.y + 1) };
    let offset = (start - a).div_euclid(29);
    let extra = leap_offset(a, b);
    let mut month = offset + 11 - i64::from(extra.is_some_and(|i| offset >= i));
    if month > 12 {
        month -= 12;
    }
    if month >= 11 && offset < 4 {
        year -= 1;
    }
    let day = (j - start + 1) as u8;
    Lunar { day, month: month as u8, year, leap: extra == Some(offset), last: day >= 29 && new_moon(k + 1) == j + 1 }
}

impl Lunar {
    pub fn can_chi(self) -> String {
        let stems = ["Canh", "Tân", "Nhâm", "Quý", "Giáp", "Ất", "Bính", "Đinh", "Mậu", "Kỷ"];
        let branches = ["Thân", "Dậu", "Tuất", "Hợi", "Tý", "Sửu", "Dần", "Mão", "Thìn", "Tỵ", "Ngọ", "Mùi"];
        format!("{} {}", stems[self.year.rem_euclid(10) as usize], branches[self.year.rem_euclid(12) as usize])
    }
    pub fn tet(self) -> bool {
        !self.leap && self.month == 1 && self.day <= 3
    }
    pub fn holiday(self) -> Option<&'static str> {
        if self.leap {
            return None;
        }
        Some(match (self.day, self.month) {
            (1..=3, 1) => "Tết Nguyên Đán",
            (15, 1) => "Rằm tháng Giêng",
            (10, 3) => "Giỗ Tổ Hùng Vương",
            (5, 5) => "Tết Đoan Ngọ",
            (15, 7) => "Lễ Vu Lan",
            (15, 8) => "Tết Trung Thu",
            (23, 12) => "Ông Công Ông Táo",
            (_, 12) if self.last => "Giao thừa",
            _ => return None,
        })
    }
    pub fn words(self) -> String {
        let day = match self.day {
            1..=10 => format!("Mùng {}", self.day),
            15 => "Rằm".into(),
            n => format!("Ngày {n}"),
        };
        let month = match self.month {
            1 => "Giêng".into(),
            12 => "Chạp".into(),
            n => n.to_string(),
        };
        let leap = if self.leap { " nhuận" } else { "" };
        format!("{day} tháng {month}{leap}, năm {}", self.can_chi())
    }
}

fn tet(year: i32) -> Date {
    let a = month_11(year - 1);
    let extra = leap_offset(a, month_11(year)).is_some_and(|i| i <= 2);
    Date::from_days(new_moon(lunation(a) + 2 + i64::from(extra)) - UNIX)
}

/// The first day of Tết on or after this date.
pub fn next_tet(date: Date) -> Date {
    if date.m <= 2 {
        let this = tet(date.y);
        if this >= date {
            return this;
        }
    }
    tet(date.y + 1)
}

pub fn days_until_tet(date: Date) -> i64 {
    next_tet(date).days() - date.days()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_year() {
        for (y, m, d) in [(2007, 2, 17), (2023, 1, 22), (2024, 2, 10), (2025, 1, 29), (2026, 2, 17), (2027, 2, 6)] {
            let date = Date::new(y, m, d);
            let l = lunar(date);
            assert_eq!((l.day, l.month, l.year, l.leap), (1, 1, y, false));
            assert_eq!(days_until_tet(date), 0);
            assert_eq!(next_tet(date.add(-1)), date);
            assert_eq!(lunar(date.add(-1)).holiday(), Some("Giao thừa"));
            assert_eq!(lunar(date.add(-2)).holiday(), None);
            for i in 0..3 {
                assert_eq!(lunar(date.add(i)).holiday(), Some("Tết Nguyên Đán"));
            }
        }
        let today = Date::new(2026, 12, 28);
        let l = lunar(today);
        assert_eq!((l.day, l.month, l.year), (20, 11, 2026));
        assert_eq!(l.words(), "Ngày 20 tháng 11, năm Bính Ngọ");
        assert_eq!(days_until_tet(today), 40);
        assert_eq!(lunar(next_tet(today)).words(), "Mùng 1 tháng Giêng, năm Đinh Mùi");
        assert_eq!(lunar(Date::new(2027, 2, 20)).words(), "Rằm tháng Giêng, năm Đinh Mùi");
    }

    #[test]
    fn repeated_months() {
        for (date, month) in [(Date::new(2023, 3, 22), 2), (Date::new(2025, 7, 25), 6)] {
            let l = lunar(date);
            assert_eq!((l.day, l.month, l.leap), (1, month, true));
            assert!(l.words().contains("nhuận"));
            assert_eq!(lunar(date.add(-1)).month, month);
        }
    }

    #[test]
    fn consecutive_days() {
        let mut prev = lunar(Date::new(1889, 12, 31));
        for j in Date::new(1890, 1, 1).days()..Date::new(2051, 1, 1).days() {
            let date = Date::from_days(j);
            let l = lunar(date);
            if l.day == 1 {
                assert!(matches!(prev.day, 29 | 30) && prev.last, "{date:?}");
                assert_eq!(l.month, if l.leap { prev.month } else { prev.month % 12 + 1 }, "{date:?}");
                if l.month == 1 && !l.leap {
                    assert_eq!(next_tet(date.add(-1)), date);
                }
            } else {
                assert_eq!(l.day, prev.day + 1, "{date:?}");
                assert_eq!((l.month, l.year, l.leap), (prev.month, prev.year, prev.leap));
            }
            if l.leap {
                assert_eq!(l.holiday(), None);
            }
            prev = l;
        }
    }
}
