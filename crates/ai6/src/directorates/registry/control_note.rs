// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a control on a charge carries: a person's words, or what the resource tools of one charge
//! leave another.

use std::fmt;

use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// What a control carries. Stored as a string when it is words, and as an object naming its
/// `kind` when it is a [`ResourceNote`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ControlNote {
    /// What a person said; empty for a plain wake.
    Text(String),
    /// A request for resources, or the answer to one.
    Resource(ResourceNote),
}

impl Default for ControlNote {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

impl ControlNote {
    /// Whether it says nothing: a plain wake.
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Text(text) if text.is_empty())
    }

    /// The words, when it is words.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Resource(_) => None,
        }
    }

    /// The request or answer, when it is one.
    pub fn resource(&self) -> Option<&ResourceNote> {
        match self {
            Self::Text(_) => None,
            Self::Resource(note) => Some(note),
        }
    }
}

impl From<&str> for ControlNote {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl<'de> Deserialize<'de> for ControlNote {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Carried;
        impl<'de> Visitor<'de> for Carried {
            type Value = ControlNote;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a note's text, or a resource note")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<ControlNote, E> {
                Ok(ControlNote::from(text))
            }

            fn visit_string<E: de::Error>(self, text: String) -> Result<ControlNote, E> {
                Ok(ControlNote::Text(text))
            }

            // Not an untagged derive: a wrong member is refused by its own name.
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<ControlNote, A::Error> {
                ResourceNote::deserialize(de::value::MapAccessDeserializer::new(map))
                    .map(ControlNote::Resource)
            }
        }
        deserializer.deserialize_any(Carried)
    }
}

/// A request or an answer made through the resource tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "body",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ResourceNote {
    /// An Operation's request of a Station.
    Request(ResourceRequest),
    /// A Station's answer to one.
    Answer(ResourceAnswer),
}

/// An Operation's request of a Station.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceRequest {
    /// The request's ID, which the answer repeats.
    pub id: String,
    /// `agent`, `theater`, `account` or `capacity`.
    pub kind: String,
    /// The Agent, Theater or pool asked for, when it names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Why it is wanted, in the asker's words. Untrusted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The Operation that asks.
    pub operation: String,
    /// The Agent in charge of the Operation that asks.
    pub agent: String,
    /// The Station asked.
    pub station: String,
}

/// A Station's answer to a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceAnswer {
    /// The request it answers.
    pub request: String,
    /// The Station that answers.
    pub station: String,
    /// What was asked: `agent`, `theater`, `account` or `capacity`.
    pub kind: String,
    /// `provided` or `refused`.
    pub answer: String,
    /// What the Station provides, when it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provided: Option<Provided>,
    /// Why not, when it does not. For a refusal the charge wrote, its words; otherwise the
    /// Station's own finding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What a Station provides for a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Provided {
    /// The pools an Agent's account may come from.
    Account(ProvidedAccount),
    /// A place: Station, Theater and Agent, and the capacity when none was named.
    Place(ProvidedPlace),
}

/// The pools that serve an Agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvidedAccount {
    /// The Agent.
    pub agent: String,
    /// The pools its account may come from.
    pub pools: Vec<String>,
    /// Said when no pool serves the Agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Where a request can be placed. Written as `station`, `theater`, `agent` (and `capacity`), or
/// `station`, `agent`, `theater` when the request named the Agent; read back in the order it was
/// written.
#[derive(Debug, Clone, PartialEq)]
pub struct ProvidedPlace {
    /// The Station.
    pub station: String,
    /// The Theater.
    pub theater: String,
    /// The Agent.
    pub agent: String,
    /// The Station's Mission capacity, when the request named no Agent or Theater.
    pub capacity: Option<usize>,
    /// Whether `agent` comes before `theater`.
    pub agent_first: bool,
}

impl Serialize for ProvidedPlace {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("station", &self.station)?;
        if self.agent_first {
            map.serialize_entry("agent", &self.agent)?;
            map.serialize_entry("theater", &self.theater)?;
        } else {
            map.serialize_entry("theater", &self.theater)?;
            map.serialize_entry("agent", &self.agent)?;
        }
        if let Some(capacity) = self.capacity {
            map.serialize_entry("capacity", &capacity)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for ProvidedPlace {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Members;
        impl<'de> Visitor<'de> for Members {
            type Value = ProvidedPlace;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a place")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ProvidedPlace, A::Error> {
                let (mut station, mut theater, mut agent, mut capacity) = (None, None, None, None);
                let mut agent_first = false;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "station" => station = Some(map.next_value()?),
                        "theater" => theater = Some(map.next_value()?),
                        "agent" => {
                            agent_first = theater.is_none();
                            agent = Some(map.next_value()?);
                        }
                        "capacity" => capacity = Some(map.next_value()?),
                        other => {
                            return Err(de::Error::unknown_field(
                                other,
                                &["station", "theater", "agent", "capacity"],
                            ));
                        }
                    }
                }
                Ok(ProvidedPlace {
                    station: station.ok_or_else(|| de::Error::missing_field("station"))?,
                    theater: theater.ok_or_else(|| de::Error::missing_field("theater"))?,
                    agent: agent.ok_or_else(|| de::Error::missing_field("agent"))?,
                    capacity,
                    agent_first,
                })
            }
        }
        deserializer.deserialize_map(Members)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_note_says_its_kind_and_words_stay_a_string() {
        let words: ControlNote = serde_json::from_str(r#""look at the disk""#).unwrap();
        assert_eq!(words.text(), Some("look at the disk"));
        assert_eq!(
            serde_json::to_string(&words).unwrap(),
            r#""look at the disk""#
        );

        let note = ControlNote::Resource(ResourceNote::Request(ResourceRequest {
            id: "r".into(),
            kind: "agent".into(),
            name: None,
            detail: None,
            operation: "G".into(),
            agent: "007".into(),
            station: "s".into(),
        }));
        let text = serde_json::to_string(&note).unwrap();
        assert!(text.starts_with(r#"{"kind":"request","body":{"#), "{text}");
        assert_eq!(serde_json::from_str::<ControlNote>(&text).unwrap(), note);
        assert_eq!(note.text(), None);

        let odd = serde_json::from_str::<ControlNote>(
            r#"{"kind":"request","body":{"id":7,"kind":"agent","operation":"G","agent":"007","station":"s"}}"#,
        )
        .unwrap_err();
        assert!(odd.to_string().contains("integer `7`"), "{odd}");
        assert!(serde_json::from_str::<ControlNote>("7").is_err());
    }
}
