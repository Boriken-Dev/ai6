//! [`Limit`]: a count or a number of bytes that may be unbounded, and the spelling of a lifted
//! bound that `ai6`'s other limit types share.
//!
//! An unbounded value is written `null`, or the string `"none"` in a format with no null (TOML).

use std::fmt;

use guatiao::schema::KindBuilder;
use guatiao::value::types::Tag;
use guatiao::{Alloc, FromValue, MapError, Schema, ToValue, Value, ValueError};
use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};

/// The word a bound that is lifted is written as.
pub const NO_BOUND: &str = "none";
/// What the word reads as in a form.
pub const NO_BOUND_LABEL: &str = "No limit";

/// Whether `value` is how a lifted bound is written: the word, or a null where a format has one.
pub fn is_no_bound(value: &Value) -> bool {
    matches!(value.tag(), Ok(Tag::GUATIAO_NULL))
        || guatiao::value::read::str_or(Some(value), "") == NO_BOUND
}

/// A lifted bound as a value: the word.
pub fn unbounded_in(alloc: Alloc) -> Result<Value, ValueError> {
    NO_BOUND.to_owned().to_value_in(alloc)
}

/// A count or a number of bytes, or no bound at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Limit(Option<u64>);

impl Limit {
    /// No bound.
    pub const UNBOUNDED: Self = Self(None);

    /// A bound of `n`.
    pub const fn at(n: u64) -> Self {
        Self(Some(n))
    }

    /// The bound, `None` when there is none.
    pub const fn get(self) -> Option<u64> {
        self.0
    }

    /// Whether `n` is within the bound: at most the bound, or anything when there is none.
    /// A value that does not fit a `u64` is outside every bound.
    pub fn allows<N: TryInto<u64>>(self, n: N) -> bool {
        match (self.0, n.try_into()) {
            (None, _) => true,
            (Some(bound), Ok(n)) => n <= bound,
            (Some(_), Err(_)) => false,
        }
    }

    /// The bound as a `usize`, for slicing and truncating: `usize::MAX` when there is none
    /// or it does not fit.
    pub fn or_max(self) -> usize {
        self.0
            .and_then(|bound| usize::try_from(bound).ok())
            .unwrap_or(usize::MAX)
    }
}

impl fmt::Display for Limit {
    /// The number, or `none`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(bound) => write!(formatter, "{bound}"),
            None => formatter.write_str("none"),
        }
    }
}

impl Serialize for Limit {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Some(bound) => serializer.serialize_u64(bound),
            None => serializer.serialize_none(),
        }
    }
}

impl<'de> Deserialize<'de> for Limit {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LimitVisitor;

        impl<'de> Visitor<'de> for LimitVisitor {
            type Value = Limit;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a whole number, 0 or more, or null or \"none\" for no bound")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Limit, E> {
                Ok(Limit::at(value))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Limit, E> {
                u64::try_from(value)
                    .map(Limit::at)
                    .map_err(|_| E::custom("a limit must be 0 or more"))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Limit, E> {
                if value == "none" {
                    Ok(Limit::UNBOUNDED)
                } else {
                    Err(E::invalid_value(de::Unexpected::Str(value), &self))
                }
            }

            fn visit_unit<E: de::Error>(self) -> Result<Limit, E> {
                Ok(Limit::UNBOUNDED)
            }

            fn visit_none<E: de::Error>(self) -> Result<Limit, E> {
                Ok(Limit::UNBOUNDED)
            }

            fn visit_some<D: Deserializer<'de>>(self, inner: D) -> Result<Limit, D::Error> {
                inner.deserialize_any(self)
            }
        }

        deserializer.deserialize_any(LimitVisitor)
    }
}

impl ToValue for Limit {
    fn to_value_in(&self, alloc: Alloc) -> Result<Value, ValueError> {
        match self.0 {
            Some(bound) => bound.to_value_in(alloc),
            None => unbounded_in(alloc),
        }
    }
}

impl FromValue for Limit {
    fn from_value(value: &Value) -> Result<Self, MapError> {
        if is_no_bound(value) {
            return Ok(Self::UNBOUNDED);
        }
        u64::from_value(value)
            .map(Self::at)
            .map_err(|_| MapError::bad_value("a whole number, 0 or more, or \"none\" for no bound"))
    }
}

/// A whole number, 0 or more, or the word for no bound.
impl Schema for Limit {
    fn kind(alloc: Alloc) -> KindBuilder {
        KindBuilder::union_in(
            alloc,
            vec![
                KindBuilder::int_bounds_in(alloc, Some(0), None),
                KindBuilder::enumeration_in(alloc, &[(NO_BOUND, NO_BOUND_LABEL)]),
            ],
        )
    }
}

mod described {
    use std::cmp::Ordering;

    use coqui_builder::Leaf;
    use coqui_builder::describe::LeafError;

    use super::{Limit, NO_BOUND};

    /// [`Limit`] as a setting a policy can judge: it reads and writes its own text (`64`, `none`),
    /// and a lifted bound orders above every number.
    impl Leaf for Limit {
        const TYPE: &'static str = "Limit";
        const ORDERED: bool = true;

        fn to_text(&self) -> String {
            self.to_string()
        }

        fn from_text(text: &str) -> Result<Self, LeafError> {
            if text == NO_BOUND {
                return Ok(Self::UNBOUNDED);
            }
            u64::from_text(text).map(Self::at)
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
