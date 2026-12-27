//! Single-pass compact JSONL deserialization for Copilot events.
//!
//! Standard [`super::typed::parse_typed_events`] parses every line into a
//! `serde_json::Value` tree (`RawEvent.data`) and then deserializes that tree
//! a second time into [`TypedEventData`], keeping both copies resident.
//!
//! Keep raw incidents and repository context for consumers that need their
//! original shape. Most events deserialize directly into the typed payload.

use std::fmt;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::de::{self, DeserializeSeed, MapAccess, Visitor};
use serde_json::Value;

use super::raw::{
    RawEvent, is_copilot_event, parse_json_line_lenient, recover_appended_record,
    visit_jsonl_raw_lines,
};
use super::typed::{TypedDataSeed, typed_data_from_raw};
use super::types::{ParsedEvents, TypedEvent, TypedEventData};
use crate::error::Result as CoreResult;
use crate::models::event_types::SessionEventType;
use crate::parsing::diagnostics::{EventParseWarning, ParseDiagnostics};
use crate::provider::NativeRecord;

/// Parse `events.jsonl` directly into compact [`TypedEvent`]s without retaining
/// duplicate `raw.data` JSON trees on known non-incident events.
#[tracing::instrument(skip_all, fields(path = %path.display()))]
pub fn parse_typed_events_compact(path: &Path) -> CoreResult<ParsedEvents> {
    parse_typed_events_compact_cancellable(path, &|| false)
}

/// Compact single-pass parse with cancellation checkpoints.
pub fn parse_typed_events_compact_cancellable(
    path: &Path,
    is_cancelled: &impl Fn() -> bool,
) -> CoreResult<ParsedEvents> {
    let mut diagnostics = ParseDiagnostics::default();
    let mut events = Vec::new();
    let mut skill_contents = super::skill_refs::SkillContentResolver::default();
    let mut malformed = 0;

    let mut push_event = |mut event: TypedEvent, warning: Option<EventParseWarning>| {
        skill_contents.observe(&mut event.typed_data);
        diagnostics.total_events += 1;
        if matches!(event.typed_data, TypedEventData::Other(_)) {
            diagnostics.fallback_events += 1;
        } else {
            diagnostics.typed_events += 1;
        }
        if let Some(ref w) = warning {
            diagnostics.record_warning(w);
        }
        events.push(event);
    };

    visit_jsonl_raw_lines(path, is_cancelled, |line_number, bytes| {
        let parsed = match std::str::from_utf8(bytes).map(str::trim) {
            Ok("") => None,
            Ok(line) => Some(parse_compact_event_line(line).map_err(|e| e.to_string())),
            Err(error) => Some(Err(format!("not UTF-8: {error}"))),
        };
        match parsed {
            None => {}
            Some(Ok((event, warning))) => push_event(event, warning),
            Some(Err(error)) => {
                malformed += 1;
                match recover_appended_record(bytes, is_copilot_event) {
                    Some(raw) => {
                        tracing::warn!(line = line_number, error = %error, "Kept the event appended after a cut-off line");
                        let (event, warning) = compact_from_raw(raw);
                        push_event(event, warning);
                    }
                    None => {
                        tracing::warn!(line = line_number, error = %error, "Skipping malformed event line");
                    }
                }
            }
        }
    })?;

    diagnostics.malformed_lines = malformed;
    diagnostics.log_summary();
    Ok(ParsedEvents {
        events,
        diagnostics,
    })
}

/// Incident details are stored verbatim. PR extraction accepts both flat
/// and nested context records from older CLI versions.
#[inline]
pub(crate) fn retains_raw_data_in_compact(event_type: &SessionEventType) -> bool {
    matches!(
        event_type,
        SessionEventType::SessionStart
            | SessionEventType::SessionResume
            | SessionEventType::SessionContextChanged
            | SessionEventType::SessionError
            | SessionEventType::SessionWarning
            | SessionEventType::SessionCompactionComplete
            | SessionEventType::SessionTruncation
            | SessionEventType::Unknown(_)
    )
}

fn compact_from_raw(mut raw: RawEvent) -> (TypedEvent, Option<EventParseWarning>) {
    let event_type = SessionEventType::parse_wire(raw.event_type.as_str());
    let (typed_data, warning) = typed_data_from_raw(&event_type, &raw.data);
    if !retains_raw_data_in_compact(&event_type) && !matches!(typed_data, TypedEventData::Other(_))
    {
        raw.data = Value::Null;
    }
    (
        TypedEvent {
            raw,
            event_type,
            typed_data,
        },
        warning,
    )
}

/// Zero-allocation peek for a trailing top-level `"type":"..."` field (e.g.
/// alphabetical JSON where `"data"` precedes `"type"`). Verified against the
/// actual `"type"` key inside `CompactEnvelopeVisitor`.
#[inline]
fn peek_trailing_event_type(line: &str) -> Option<SessionEventType> {
    let body = line.trim_end().strip_suffix('}')?.trim_end();
    let without_quote = body.strip_suffix('"')?;
    let quote_start = without_quote.rfind('"')?;
    let raw_val = &without_quote[quote_start + 1..];
    if raw_val.as_bytes().contains(&b'\\') {
        return None;
    }
    let before = without_quote[..quote_start]
        .trim_end()
        .strip_suffix(':')?
        .trim_end();
    before
        .ends_with("\"type\"")
        .then(|| SessionEventType::parse_wire(raw_val))
}

/// Deserialize one JSONL line directly into a compact [`TypedEvent`], falling
/// back to `parse_json_line_lenient` + `typed_data_from_raw` on schema drift,
/// escaped keys, or lone UTF-16 surrogates.
pub(super) fn parse_compact_event_line(
    line: &str,
) -> serde_json::Result<(TypedEvent, Option<EventParseWarning>)> {
    let hint = peek_trailing_event_type(line);
    let mut de = serde_json::Deserializer::from_str(line);
    if let Ok(event) = CompactEnvelopeSeed(hint).deserialize(&mut de)
        && de.end().is_ok()
    {
        return Ok((event.event, event.warning));
    }
    Ok(compact_from_raw(parse_json_line_lenient(line)?))
}

struct CompactEnvelope {
    event: TypedEvent,
    warning: Option<EventParseWarning>,
}

struct CompactEnvelopeSeed(Option<SessionEventType>);

impl<'de> DeserializeSeed<'de> for CompactEnvelopeSeed {
    type Value = CompactEnvelope;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(CompactEnvelopeVisitor { hint: self.0 })
    }
}

struct CompactEnvelopeVisitor {
    hint: Option<SessionEventType>,
}

impl<'de> Visitor<'de> for CompactEnvelopeVisitor {
    type Value = CompactEnvelope;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a Copilot JSONL event object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut raw_type: Option<String> = None;
        let mut parsed_type: Option<SessionEventType> = None;
        let mut used_hint = false;
        let mut id: Option<String> = None;
        let mut timestamp: Option<DateTime<Utc>> = None;
        let mut parent_id: Option<String> = None;
        let mut agent_id: Option<String> = None;
        let mut native: Option<NativeRecord> = None;
        let mut typed_data: Option<TypedEventData> = None;
        let mut raw_data: Option<Value> = None;
        let mut seen = 0_u8;

        while let Some(key) = map.next_key::<&str>()? {
            // Reject duplicate fields (even nulls), just like RawEvent.
            // A second type could disagree with data already deserialized.
            const FIELDS: [&str; 7] = [
                "type",
                "id",
                "timestamp",
                "parentId",
                "agentId",
                "native",
                "data",
            ];
            if let Some(i) = FIELDS.iter().position(|field| *field == key) {
                if seen & (1 << i) != 0 {
                    return Err(de::Error::duplicate_field(FIELDS[i]));
                }
                seen |= 1 << i;
            }
            match key {
                "type" => {
                    let s: String = map.next_value()?;
                    let et = SessionEventType::parse_wire(&s);
                    if used_hint && self.hint.as_ref() != Some(&et) {
                        return Err(de::Error::custom("event type hint mismatch"));
                    }
                    parsed_type = Some(et);
                    raw_type = Some(s);
                }
                "id" => id = map.next_value()?,
                "timestamp" => timestamp = map.next_value()?,
                "parentId" => parent_id = map.next_value()?,
                "agentId" => agent_id = map.next_value()?,
                "native" => native = map.next_value()?,
                "data" => {
                    let target = match parsed_type.as_ref() {
                        Some(et) => Some(et),
                        None => {
                            if let Some(et) = self.hint.as_ref() {
                                used_hint = true;
                                Some(et)
                            } else {
                                None
                            }
                        }
                    };
                    match target {
                        Some(et) if !retains_raw_data_in_compact(et) => {
                            typed_data = Some(map.next_value_seed(TypedDataSeed(et))?);
                        }
                        _ => {
                            raw_data = Some(map.next_value()?);
                        }
                    }
                }
                _ => {
                    let _ = map.next_value::<de::IgnoredAny>()?;
                }
            }
        }

        let raw_type = raw_type.ok_or_else(|| de::Error::missing_field("type"))?;
        let event_type = parsed_type.unwrap_or_else(|| SessionEventType::parse_wire(&raw_type));

        let (typed_data, warning, data_value) = match (typed_data, raw_data) {
            (Some(td), None) => (td, None, Value::Null),
            (None, Some(val)) => {
                if retains_raw_data_in_compact(&event_type) {
                    let (td, warn) = typed_data_from_raw(&event_type, &val);
                    (td, warn, val)
                } else {
                    // On drift the outer parser retries with the full envelope.
                    let td = TypedDataSeed(&event_type)
                        .deserialize(val)
                        .map_err(de::Error::custom)?;
                    (td, None, Value::Null)
                }
            }
            _ => return Err(de::Error::missing_field("data")),
        };

        Ok(CompactEnvelope {
            event: TypedEvent {
                raw: RawEvent {
                    event_type: raw_type,
                    data: data_value,
                    id,
                    timestamp,
                    parent_id,
                    agent_id,
                    native,
                },
                event_type,
                typed_data,
            },
            warning,
        })
    }
}
