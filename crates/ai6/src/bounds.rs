//! The value types of limits and durations in settings: [`Limit`] (a count or a size that may
//! be unbounded), [`Seconds`] (a duration) and [`TimeLimit`] (a duration that may be
//! unbounded), and [`past_default`], which states the settings past their defaults as notices.
//!
//! An unbounded value is written `null`, or the string `"none"` in a format with no null
//! (TOML). A duration is a number of seconds, whole or fractional, finite and not negative.

use std::fmt;
use std::time::Duration;

use guatiao::schema::KindBuilder;
use guatiao::{Alloc, FromValue, MapError, Number, Schema, ToValue, Value, ValueError};
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize, Serializer};

use ai6_api::{NO_BOUND, NO_BOUND_LABEL, is_no_bound, unbounded_in};

use crate::station::settings_status::SettingsNotice;

/// A number of seconds, for a renderer to show as a length of time.
const SECONDS_FORMAT: &str = "seconds";

fn seconds_kind(alloc: Alloc) -> KindBuilder {
    KindBuilder::float_bounds_in(alloc, Some(0.0), None).format(SECONDS_FORMAT)
}

/// A duration as a number that keeps its fraction: `7200.0`, as the files spell one.
fn seconds_to_value(duration: Duration, alloc: Alloc) -> Result<Value, ValueError> {
    Ok(Number::new_in(alloc, &format!("{:?}", duration.as_secs_f64()))?.into())
}

fn seconds_value(value: &Value) -> Result<Duration, MapError> {
    seconds_from(f64::from_value(value)?).map_err(MapError::bad_value)
}

pub use ai6_api::Limit;

/// `text` on one line, its control characters spaces, within `bytes`: a longer one is cut on a
/// character and ends in `…`. For a record's line, such as an audit target or a timeline reason.
pub fn one_line_cut(text: &str, bytes: Limit) -> String {
    let mut line: String = text
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    if !bytes.allows(line.len()) {
        let mut end = bytes.or_max().saturating_sub('…'.len_utf8());
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        line.truncate(end);
        line.push('…');
    }
    line
}

/// The first `bytes` bytes of `text`, ending on a character, and how many more there were when
/// there were more.
pub fn first_bytes(text: &str, bytes: Limit) -> String {
    if bytes.allows(text.len()) {
        return text.to_owned();
    }
    let mut end = bytes.or_max();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} more bytes)", &text[..end], text.len() - end)
}

/// `text` within `bytes`, for a place that holds no more: a longer one is cut on a character and
/// says at its end how many bytes were left out, when the bound has room for that.
pub fn within_bytes(text: &str, bytes: Limit) -> String {
    if bytes.allows(text.len()) {
        return text.to_owned();
    }
    let most = bytes.or_max();
    let cut_at = |mut end: usize| {
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        end
    };
    // Room for the mark with the largest number it can hold; the real one is no longer.
    let room = format!("… ({} more bytes)", text.len()).len();
    let Some(kept) = most.checked_sub(room) else {
        return text[..cut_at(most)].to_owned();
    };
    let end = cut_at(kept);
    format!("{}… ({} more bytes)", &text[..end], text.len() - end)
}

/// The first `chars` characters of `text`, and how many more there were at its end when there
/// were more.
pub fn first_chars(text: &str, chars: Limit) -> String {
    let Some((end, _)) = text.char_indices().nth(chars.or_max()) else {
        return text.to_owned();
    };
    let left = text[end..].chars().count();
    format!("{}… ({left} more characters)", &text[..end])
}

/// A duration read and written as a number of seconds, whole or fractional, finite and not
/// negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Seconds(pub Duration);

impl ToValue for Seconds {
    fn to_value_in(&self, alloc: Alloc) -> Result<Value, ValueError> {
        seconds_to_value(self.0, alloc)
    }
}

impl FromValue for Seconds {
    fn from_value(value: &Value) -> Result<Self, MapError> {
        seconds_value(value).map(Self)
    }
}

impl Schema for Seconds {
    fn kind(alloc: Alloc) -> KindBuilder {
        seconds_kind(alloc)
    }
}

impl Seconds {
    /// `seconds` whole seconds.
    pub const fn new(seconds: u64) -> Self {
        Self(Duration::from_secs(seconds))
    }
}

impl Serialize for Seconds {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0.as_secs_f64())
    }
}

impl<'de> Deserialize<'de> for Seconds {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let seconds = f64::deserialize(deserializer)?;
        seconds_from(seconds).map(Self).map_err(de::Error::custom)
    }
}

fn seconds_from(seconds: f64) -> Result<Duration, &'static str> {
    Duration::try_from_secs_f64(seconds).map_err(|_| "seconds must be a finite number, 0 or more")
}

/// A rate that may be unbounded: a number per second, or null or `"none"` for none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rate(Option<f64>);

impl Rate {
    /// No bound.
    pub const UNBOUNDED: Self = Self(None);

    /// A bound of `per_second`.
    pub const fn at(per_second: f64) -> Self {
        Self(Some(per_second))
    }

    /// The bound, `None` when there is none.
    pub const fn get(self) -> Option<f64> {
        self.0
    }
}

impl ToValue for Rate {
    fn to_value_in(&self, alloc: Alloc) -> Result<Value, ValueError> {
        match self.0 {
            Some(rate) => Ok(Number::new_in(alloc, &format!("{rate:?}"))?.into()),
            None => unbounded_in(alloc),
        }
    }
}

impl FromValue for Rate {
    fn from_value(value: &Value) -> Result<Self, MapError> {
        if is_no_bound(value) {
            return Ok(Self::UNBOUNDED);
        }
        let rate = f64::from_value(value)?;
        if !rate.is_finite() || rate < 0.0 {
            return Err(MapError::bad_value(
                "a rate must be a finite number, 0 or more",
            ));
        }
        Ok(Self::at(rate))
    }
}

/// A number per second, or the word for no bound.
impl Schema for Rate {
    fn kind(alloc: Alloc) -> KindBuilder {
        KindBuilder::union_in(
            alloc,
            vec![
                KindBuilder::float_bounds_in(alloc, Some(0.0), None),
                KindBuilder::enumeration_in(alloc, &[(NO_BOUND, NO_BOUND_LABEL)]),
            ],
        )
    }
}

impl fmt::Display for Rate {
    /// The number, or `none`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(rate) => write!(formatter, "{rate}"),
            None => formatter.write_str("none"),
        }
    }
}

/// A duration that may be unbounded: a number of seconds, or null or `"none"` for none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeLimit(Option<Duration>);

impl TimeLimit {
    /// No bound.
    pub const UNBOUNDED: Self = Self(None);

    /// A bound of `duration`.
    pub const fn at(duration: Duration) -> Self {
        Self(Some(duration))
    }

    /// A bound of `seconds` whole seconds.
    pub const fn secs(seconds: u64) -> Self {
        Self(Some(Duration::from_secs(seconds)))
    }

    /// The bound, `None` when there is none.
    pub const fn get(self) -> Option<Duration> {
        self.0
    }

    /// Whether `duration` is within the bound.
    pub fn allows(self, duration: Duration) -> bool {
        self.0.is_none_or(|bound| duration <= bound)
    }

    /// Whether `seconds`, such as a difference of Unix times, is within the bound.
    pub fn allows_secs(self, seconds: f64) -> bool {
        self.0.is_none_or(|bound| seconds <= bound.as_secs_f64())
    }

    /// The bound in seconds, `f64::INFINITY` when there is none.
    pub fn as_secs_f64(self) -> f64 {
        self.0.map_or(f64::INFINITY, |bound| bound.as_secs_f64())
    }
}

impl ToValue for TimeLimit {
    fn to_value_in(&self, alloc: Alloc) -> Result<Value, ValueError> {
        match self.0 {
            Some(bound) => seconds_to_value(bound, alloc),
            None => unbounded_in(alloc),
        }
    }
}

impl FromValue for TimeLimit {
    fn from_value(value: &Value) -> Result<Self, MapError> {
        if is_no_bound(value) {
            return Ok(Self::UNBOUNDED);
        }
        seconds_value(value).map(Self::at)
    }
}

/// A number of seconds, or the word for no bound.
impl Schema for TimeLimit {
    fn kind(alloc: Alloc) -> KindBuilder {
        KindBuilder::union_in(
            alloc,
            vec![
                seconds_kind(alloc),
                KindBuilder::enumeration_in(alloc, &[(NO_BOUND, NO_BOUND_LABEL)]),
            ],
        )
        .format(SECONDS_FORMAT)
    }
}

impl fmt::Display for TimeLimit {
    /// The number of seconds, or `none`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(bound) => write!(formatter, "{} s", bound.as_secs_f64()),
            None => formatter.write_str("none"),
        }
    }
}

impl Serialize for TimeLimit {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Some(bound) => serializer.serialize_f64(bound.as_secs_f64()),
            None => serializer.serialize_none(),
        }
    }
}

impl<'de> Deserialize<'de> for TimeLimit {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TimeLimitVisitor;

        impl<'de> Visitor<'de> for TimeLimitVisitor {
            type Value = TimeLimit;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a number of seconds, 0 or more, or null or \"none\"")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<TimeLimit, E> {
                Ok(TimeLimit::secs(value))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<TimeLimit, E> {
                self.visit_f64(value as f64)
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<TimeLimit, E> {
                seconds_from(value).map(TimeLimit::at).map_err(E::custom)
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<TimeLimit, E> {
                if value == "none" {
                    Ok(TimeLimit::UNBOUNDED)
                } else {
                    Err(E::invalid_value(de::Unexpected::Str(value), &self))
                }
            }

            fn visit_unit<E: de::Error>(self) -> Result<TimeLimit, E> {
                Ok(TimeLimit::UNBOUNDED)
            }

            fn visit_none<E: de::Error>(self) -> Result<TimeLimit, E> {
                Ok(TimeLimit::UNBOUNDED)
            }

            fn visit_some<D: Deserializer<'de>>(self, inner: D) -> Result<TimeLimit, D::Error> {
                inner.deserialize_any(self)
            }
        }

        deserializer.deserialize_any(TimeLimitVisitor)
    }
}

/// One notice per setting in `current` past its value in `default`, both the serialized form of
/// the same settings struct: its path is `prefix` and the keys down to the setting, joined by
/// dots, with the value and the default.
///
/// A number is past its default when it is larger, and no bound (`null`) is past any number;
/// for a key named in `smaller_is_past` (by its own name or its whole path) when it is
/// smaller. Values that are not numbers or `null` are not compared.
pub fn past_default(
    prefix: &str,
    current: &(impl Serialize + ?Sized),
    default: &(impl Serialize + ?Sized),
    smaller_is_past: &[&str],
) -> Vec<SettingsNotice> {
    let (Some(current), Some(default)) = (Setting::of(current), Setting::of(default)) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    walk(prefix, "", &current, &default, smaller_is_past, &mut lines);
    lines
}

/// What [`past_default`] compares of a setting: a table of settings, a number, no bound, or something
/// it does not compare.
enum Setting {
    Table(Vec<(String, Setting)>),
    Number(serde_json::Number),
    NoBound,
    Word(String),
    Other,
}

impl Setting {
    fn of(settings: &(impl Serialize + ?Sized)) -> Option<Self> {
        let text = serde_json::to_vec(settings).ok()?;
        serde_json::from_slice(&text).ok()
    }

    fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Table(members) => members
                .iter()
                .find_map(|(name, member)| (name == key).then_some(member)),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for Setting {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Members;

        impl<'de> Visitor<'de> for Members {
            type Value = Setting;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("settings")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Setting, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry::<String, Setting>()? {
                    members.push(member);
                }
                Ok(Setting::Table(members))
            }

            fn visit_unit<E: de::Error>(self) -> Result<Setting, E> {
                Ok(Setting::NoBound)
            }

            fn visit_none<E: de::Error>(self) -> Result<Setting, E> {
                Ok(Setting::NoBound)
            }

            fn visit_some<D: Deserializer<'de>>(self, inner: D) -> Result<Setting, D::Error> {
                inner.deserialize_any(self)
            }

            fn visit_str<E: de::Error>(self, word: &str) -> Result<Setting, E> {
                Ok(Setting::Word(word.to_owned()))
            }

            fn visit_u64<E: de::Error>(self, number: u64) -> Result<Setting, E> {
                Ok(Setting::Number(number.into()))
            }

            fn visit_i64<E: de::Error>(self, number: i64) -> Result<Setting, E> {
                Ok(Setting::Number(number.into()))
            }

            fn visit_f64<E: de::Error>(self, number: f64) -> Result<Setting, E> {
                Ok(serde_json::Number::from_f64(number).map_or(Setting::Other, Setting::Number))
            }

            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Setting, E> {
                Ok(Setting::Other)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Setting, A::Error> {
                while items.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Setting::Other)
            }
        }

        deserializer.deserialize_any(Members)
    }
}

fn walk(
    path: &str,
    key: &str,
    current: &Setting,
    default: &Setting,
    smaller_is_past: &[&str],
    lines: &mut Vec<SettingsNotice>,
) {
    match (current, default) {
        (Setting::Table(current), default @ Setting::Table(_)) => {
            for (key, value) in current {
                if let Some(default) = default.get(key) {
                    let path = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    walk(&path, key, value, default, smaller_is_past, lines);
                }
            }
        }
        (Setting::NoBound, Setting::Number(default)) => {
            lines.push(SettingsNotice::non_default(path, "none", default));
        }
        (Setting::Word(word), Setting::Number(default)) if word == NO_BOUND => {
            lines.push(SettingsNotice::non_default(path, "none", default));
        }
        (Setting::Number(value), Setting::Number(bound)) => {
            let (Some(value_f), Some(bound_f)) = (value.as_f64(), bound.as_f64()) else {
                return;
            };
            let inverted = smaller_is_past
                .iter()
                .any(|name| *name == key || *name == path);
            let is_past = if inverted {
                value_f < bound_f
            } else {
                value_f > bound_f
            };
            if is_past {
                lines.push(SettingsNotice::non_default(path, value, bound));
            }
        }
        _ => {}
    }
}

/// The text of a bound that is lifted, in the spelling a policy writes.
const NONE_TEXT: &str = "none";

/// [`Limit`], [`Seconds`] and [`TimeLimit`] as settings a policy can judge: each reads and
/// writes its own text (`64`, `30s`, `none`), and a lifted bound orders above every number, so
/// a setting that declares `rank = "descending"` ranks it lowest.
mod described {
    use std::cmp::Ordering;
    use std::time::Duration;

    use coqui_builder::Leaf;
    use coqui_builder::describe::LeafError;

    use super::{NONE_TEXT, Rate, Seconds, TimeLimit};

    impl Leaf for Rate {
        const TYPE: &'static str = "Rate";
        const ORDERED: bool = true;

        fn to_text(&self) -> String {
            self.to_string()
        }

        fn from_text(text: &str) -> Result<Self, LeafError> {
            if text == NONE_TEXT {
                return Ok(Self::UNBOUNDED);
            }
            match f64::from_text(text)? {
                rate if rate >= 0.0 => Ok(Self::at(rate)),
                _ => Err(LeafError::Invalid { type_name: "Rate" }),
            }
        }

        fn order(a: &Self, b: &Self) -> Option<Ordering> {
            match (a.get(), b.get()) {
                (Some(a), Some(b)) => a.partial_cmp(&b),
                (None, None) => Some(Ordering::Equal),
                (None, Some(_)) => Some(Ordering::Greater),
                (Some(_), None) => Some(Ordering::Less),
            }
        }
    }

    impl Leaf for Seconds {
        const TYPE: &'static str = "Seconds";
        const ORDERED: bool = true;

        fn to_text(&self) -> String {
            self.0.to_text()
        }

        fn from_text(text: &str) -> Result<Self, LeafError> {
            Duration::from_text(text).map(Self)
        }

        fn order(a: &Self, b: &Self) -> Option<Ordering> {
            Some(a.0.cmp(&b.0))
        }
    }

    impl Leaf for TimeLimit {
        const TYPE: &'static str = "TimeLimit";
        const ORDERED: bool = true;

        fn to_text(&self) -> String {
            self.get()
                .map_or_else(|| NONE_TEXT.to_owned(), |bound| bound.to_text())
        }

        fn from_text(text: &str) -> Result<Self, LeafError> {
            if text == NONE_TEXT {
                return Ok(Self::UNBOUNDED);
            }
            Duration::from_text(text).map(Self::at)
        }

        fn order(a: &Self, b: &Self) -> Option<Ordering> {
            Some(match (a.get(), b.get()) {
                (Some(a), Some(b)) => a.cmp(&b),
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Deserialize, Serialize)]
    struct Holder {
        limit: Limit,
        time: TimeLimit,
    }

    #[test]
    fn a_limit_reads_a_number_null_or_none_in_every_format() {
        let toml: Holder = toml::from_str("limit = 3\ntime = 1.5").unwrap();
        assert_eq!(toml.limit, Limit::at(3));
        assert_eq!(toml.time, TimeLimit::at(Duration::from_millis(1500)));
        let none: Holder = toml::from_str("limit = \"none\"\ntime = \"none\"").unwrap();
        assert_eq!(none.limit, Limit::UNBOUNDED);
        assert_eq!(none.time, TimeLimit::UNBOUNDED);
        let json: Holder = serde_json::from_str(r#"{"limit": null, "time": 2}"#).unwrap();
        assert_eq!(json.limit, Limit::UNBOUNDED);
        assert_eq!(json.time, TimeLimit::secs(2));
        let yaml: Holder = serde_saphyr::from_str("limit: 7\ntime: ~\n").unwrap();
        assert_eq!(yaml.limit, Limit::at(7));
        assert_eq!(yaml.time, TimeLimit::UNBOUNDED);
        for refused in [
            r#"{"limit": -1, "time": 1}"#,
            r#"{"limit": "many", "time": 1}"#,
            r#"{"limit": 1.5, "time": 1}"#,
            r#"{"limit": 1, "time": -1}"#,
        ] {
            assert!(
                serde_json::from_str::<Holder>(refused).is_err(),
                "{refused}"
            );
        }
        assert_eq!(
            serde_json::to_string(&Holder {
                limit: Limit::UNBOUNDED,
                time: TimeLimit::secs(3)
            })
            .unwrap(),
            r#"{"limit":null,"time":3.0}"#
        );
    }

    #[test]
    fn a_limit_allows_up_to_its_bound() {
        assert!(Limit::at(2).allows(2_usize));
        assert!(!Limit::at(2).allows(3_u64));
        assert!(Limit::UNBOUNDED.allows(u64::MAX));
        assert!(!Limit::at(2).allows(-1_i64));
        assert_eq!(Limit::at(5).or_max(), 5);
        assert_eq!(Limit::UNBOUNDED.or_max(), usize::MAX);
        assert!(TimeLimit::secs(1).allows(Duration::from_secs(1)));
        assert!(!TimeLimit::secs(1).allows_secs(1.5));
        assert!(TimeLimit::UNBOUNDED.allows_secs(f64::MAX));
    }

    #[test]
    fn past_default_names_each_setting_past_its_default() {
        let default = serde_json::json!({"a": {"count": 5, "min": 4, "off": 1}, "b": 2});
        let current = serde_json::json!({"a": {"count": 6, "min": 3, "off": null}, "b": 1});
        let notices = past_default("x", &current, &default, &["min"]);
        let rendered = crate::station::settings_status::lines(&notices);
        assert_eq!(
            rendered,
            [
                "x.a.count = 6 (default: 5)",
                "x.a.min = 3 (default: 4)",
                "x.a.off = none (default: 1)",
            ]
        );
        for line in &rendered {
            assert_eq!(crate::retired_words::found_in(line), None, "{line}");
        }
        assert!(past_default("x", &default, &default, &[]).is_empty());
    }

    /// A policy writes a bound as text and ranks a lifted bound above every number.
    #[test]
    fn a_bound_is_a_setting_of_text_and_none_orders_above_every_number() {
        use coqui_builder::Leaf;
        use std::cmp::Ordering;

        for text in ["none", "64", "0"] {
            assert_eq!(Limit::from_text(text).unwrap().to_text(), text);
        }
        for text in ["none", "30s", "250ms"] {
            assert_eq!(TimeLimit::from_text(text).unwrap().to_text(), text);
        }
        assert_eq!(Seconds::from_text("7200.0").unwrap(), Seconds::new(7200));
        assert_eq!(Seconds::new(7200).to_text(), "7200s");
        assert!(Limit::from_text("-1").is_err());
        assert_eq!(
            <Limit as Leaf>::order(&Limit::UNBOUNDED, &Limit::at(u64::MAX)),
            Some(Ordering::Greater)
        );
        assert_eq!(
            <TimeLimit as Leaf>::order(&TimeLimit::secs(5), &TimeLimit::UNBOUNDED),
            Some(Ordering::Less)
        );
    }

    #[test]
    fn a_line_of_a_record_is_one_line_within_its_bytes_and_marked_when_cut() {
        assert_eq!(one_line_cut("a\nb\tc", Limit::at(5)), "a b c");
        assert_eq!(one_line_cut("abcdef", Limit::at(5)), "ab…");
        // The cut falls on a character: two of `é` and the mark are seven bytes.
        assert_eq!(one_line_cut("éééé", Limit::at(7)), "éé…");
        assert_eq!(one_line_cut("éééé", Limit::at(6)), "é…");
        assert_eq!(one_line_cut("abcdef", Limit::UNBOUNDED), "abcdef");
    }

    #[test]
    fn a_text_held_within_a_bound_says_what_was_left_out_and_stays_within_it() {
        assert_eq!(within_bytes("abc", Limit::at(3)), "abc");
        assert_eq!(within_bytes("abc", Limit::UNBOUNDED), "abc");
        let long = "é".repeat(50);
        for most in 0..100 {
            let held = within_bytes(&long, Limit::at(most as u64));
            assert!(held.len() <= most, "{most}: {held}");
        }
        // 100 bytes: the mark takes 20 of the 31, and the 11 left hold five of `é`.
        assert_eq!(
            within_bytes(&long, Limit::at(31)),
            format!("{}… (90 more bytes)", "é".repeat(5))
        );
        // No room for the mark: only the cut.
        assert_eq!(within_bytes(&long, Limit::at(5)), "éé");
    }

    #[test]
    fn a_cut_text_says_how_much_was_left_out() {
        assert_eq!(first_bytes("abc", Limit::at(3)), "abc");
        assert_eq!(first_bytes("éa", Limit::at(1)), "… (3 more bytes)");
        assert_eq!(first_bytes("abcdef", Limit::at(4)), "abcd… (2 more bytes)");
        assert_eq!(first_chars("ééé", Limit::at(3)), "ééé");
        assert_eq!(first_chars("éééa", Limit::at(2)), "éé… (2 more characters)");
        assert_eq!(first_chars("abc", Limit::UNBOUNDED), "abc");
    }
}
