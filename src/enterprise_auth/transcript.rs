//! Validate the structured transcript while keeping content only in the raw manifest.
use super::{Object, TextString, valid_uuid, validated_string};
use serde::{Deserialize, Deserializer, de};
use std::{collections::BTreeSet, fmt};

pub(super) enum Transcript {
    Plain,
    Structured(StructuredTranscript),
    Null,
}

impl Transcript {
    pub(super) fn valid(&self, version: u8, duration_ms: Option<u64>) -> bool {
        match (version, self) {
            (1 | 2, Self::Plain | Self::Null) => true,
            (3, Self::Structured(value)) => {
                value.sample_rate_hz == 16_000
                    && (1..=(1u64 << 53) - 1).contains(&value.recording_samples)
                    && Some(value.recording_samples / 16) == duration_ms
                    && value.segments.max_end <= value.recording_samples
            }
            _ => false,
        }
    }

    pub(super) fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

impl<'de> Deserialize<'de> for Transcript {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TranscriptVisitor;
        impl<'de> de::Visitor<'de> for TranscriptVisitor {
            type Value = Transcript;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a transcript string or structured transcript object")
            }

            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(Transcript::Plain)
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(Transcript::Null)
            }

            fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                StructuredTranscript::deserialize(de::value::MapAccessDeserializer::new(map))
                    .map(Transcript::Structured)
            }
        }
        deserializer.deserialize_any(TranscriptVisitor)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StructuredTranscript {
    sample_rate_hz: u32,
    recording_samples: u64,
    segments: Segments,
}

struct Segments {
    max_end: u64,
}

impl<'de> Deserialize<'de> for Segments {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SegmentsVisitor;
        impl<'de> de::Visitor<'de> for SegmentsVisitor {
            type Value = Segments;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a nonempty ordered array of transcript segments")
            }

            fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
                let mut ids = BTreeSet::new();
                let mut previous = None;
                let mut max_end = 0;
                while let Some(Object(segment)) = seq.next_element::<Object<Segment>>()? {
                    let order = (segment.start_sample, segment.id);
                    if segment.start_sample >= segment.end_sample
                        || previous.is_some_and(|prior| order <= prior)
                        || !ids.insert(segment.id)
                    {
                        return Err(de::Error::custom(
                            "invalid transcript segment ordering or range",
                        ));
                    }
                    previous = Some(order);
                    max_end = max_end.max(segment.end_sample);
                }
                if ids.is_empty() {
                    return Err(de::Error::custom("empty transcript segments"));
                }
                Ok(Segments { max_end })
            }
        }
        deserializer.deserialize_seq(SegmentsVisitor)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    #[serde(deserialize_with = "segment_id")]
    id: u128,
    start_sample: u64,
    end_sample: u64,
    #[serde(rename = "text")]
    _text: TextString,
    #[serde(default, rename = "speaker_id", deserialize_with = "speaker_reference")]
    _speaker_id: Option<()>,
}

fn segment_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u128, D::Error> {
    struct IdVisitor;
    impl de::Visitor<'_> for IdVisitor {
        type Value = u128;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a canonical non-nil segment UUID")
        }

        fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
            if !valid_uuid(value) {
                return Err(de::Error::custom("invalid transcript segment ID"));
            }
            uuid::Uuid::try_parse(value)
                .map(|id| id.as_u128())
                .map_err(|_| de::Error::custom("invalid transcript segment ID"))
        }
    }
    deserializer.deserialize_str(IdVisitor)
}

fn speaker_reference<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<()>, D::Error> {
    validated_string(deserializer, |value| {
        (1..=256).contains(&value.len())
            && value.trim() == value
            && !value.chars().any(char::is_control)
    })
    .map(Some)
}

#[cfg(test)]
mod tests {
    use crate::enterprise_auth::Manifest;
    use serde_json::{Value, json};

    fn fixture() -> Value {
        serde_json::from_slice(include_bytes!(
            "../../tests/fixtures/drain/sample-transcript.json"
        ))
        .unwrap()
    }

    fn accepts(value: &Value) -> bool {
        Manifest::parse(&serde_json::to_vec(value).unwrap()).is_ok()
    }

    #[test]
    fn v3_preserves_sample_precision_overlap_and_unknown_speakers() {
        let original = fixture();
        let manifest = Manifest::parse(&serde_json::to_vec(&original).unwrap()).unwrap();
        assert_eq!(manifest.recorded_duration_ms, Some(6000));
        assert_eq!(manifest.revision, 1);
        assert_eq!(
            original["text"]["transcript"]["segments"][1]["start_sample"],
            12000
        );
        assert!(
            original["text"]["transcript"]["segments"][2]
                .get("speaker_id")
                .is_none()
        );

        let mut sub_ms = original.clone();
        sub_ms["recorded_duration_ms"] = json!(0);
        sub_ms["text"]["transcript"]["recording_samples"] = json!(15);
        let mut segment = sub_ms["text"]["transcript"]["segments"][2].clone();
        segment["start_sample"] = json!(0);
        segment["end_sample"] = json!(14);
        segment["text"] = json!(" \n");
        sub_ms["text"]["transcript"]["segments"] = json!([segment]);
        assert!(accepts(&sub_ms));

        let mut tied = original.clone();
        tied["text"]["transcript"]["segments"][1]["start_sample"] = json!(0);
        assert!(accepts(&tied));
        tied["text"]["transcript"]["segments"]
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        assert!(!accepts(&tied));
    }

    #[test]
    fn v3_rejects_malformed_segments_and_inconsistent_recording_clock() {
        let original = fixture();
        for (field, invalid) in [
            ("sample_rate_hz", json!(48000)),
            ("sample_rate_hz", Value::Null),
            ("recording_samples", json!(0)),
            ("recording_samples", json!(9007199254740992u64)),
            ("recording_samples", json!(32014)),
            ("recording_samples", json!(96000.5)),
            ("recording_samples", Value::Null),
            ("segments", json!([])),
            ("segments", Value::Null),
            ("unknown", json!(1)),
        ] {
            let mut value = original.clone();
            value["text"]["transcript"][field] = invalid;
            assert!(!accepts(&value), "{field}");
        }
        let mut wrong_duration = original.clone();
        wrong_duration["recorded_duration_ms"] = json!(5999);
        assert!(!accepts(&wrong_duration));
        for (field, invalid) in [
            ("id", json!("70000000-0000-4000-8000-00000000000A")),
            ("id", json!("00000000-0000-0000-0000-000000000000")),
            ("id", json!(1)),
            ("start_sample", json!(-1)),
            ("start_sample", json!(16000)),
            ("end_sample", json!(0)),
            ("end_sample", json!(96001)),
            ("end_sample", json!(1.5)),
            ("text", Value::Null),
            ("text", json!(12)),
            ("speaker_id", Value::Null),
            ("speaker_id", json!("")),
            ("speaker_id", json!(" speaker_0")),
            ("speaker_id", json!("speaker_0\n")),
            ("speaker_id", json!("x".repeat(257))),
            ("speaker_id", json!(false)),
            ("user_id", json!("20000000-0000-4000-8000-000000000001")),
        ] {
            let mut value = original.clone();
            value["text"]["transcript"]["segments"][0][field] = invalid;
            assert!(!accepts(&value), "{field}");
        }
        let mut duplicate = original.clone();
        duplicate["text"]["transcript"]["segments"][2]["id"] =
            duplicate["text"]["transcript"]["segments"][0]["id"].clone();
        assert!(!accepts(&duplicate));
        let mut reordered = original.clone();
        reordered["text"]["transcript"]["segments"]
            .as_array_mut()
            .unwrap()
            .swap(0, 2);
        assert!(!accepts(&reordered));
        let mut positional = original.clone();
        positional["text"]["transcript"]["segments"][0] = json!(["id", 0, 16, "text"]);
        assert!(!accepts(&positional));
        let raw = serde_json::to_string(&original).unwrap();
        for duplicate in [
            raw.replacen(
                "\"sample_rate_hz\":16000",
                "\"sample_rate_hz\":16000,\"sample_rate_hz\":16000",
                1,
            ),
            raw.replacen(
                "\"start_sample\":0",
                "\"start_sample\":0,\"start_sample\":0",
                1,
            ),
        ] {
            assert!(Manifest::parse(duplicate.as_bytes()).is_err());
        }
    }

    #[test]
    fn v3_requires_structured_transcripts_without_upgrading_legacy_events() {
        let original = fixture();
        for version in [1, 2] {
            let mut legacy = original.clone();
            legacy["version"] = json!(version);
            if version == 1 {
                legacy
                    .as_object_mut()
                    .unwrap()
                    .remove("recorded_duration_ms");
                legacy
                    .as_object_mut()
                    .unwrap()
                    .remove("recording_started_at_ms");
            }
            assert!(!accepts(&legacy));
            for transcript in [json!("legacy flat text"), Value::Null] {
                legacy["text"]["transcript"] = transcript;
                assert!(accepts(&legacy));
            }
        }
        for invalid in [json!("flat text"), Value::Null, json!([])] {
            let mut value = original.clone();
            value["text"]["transcript"] = invalid;
            assert!(!accepts(&value));
        }
        for text in [
            json!({"summary": "Summary only"}),
            json!({"action_items": []}),
        ] {
            let mut without_transcript = original.clone();
            without_transcript
                .as_object_mut()
                .unwrap()
                .remove("outcome");
            without_transcript["text"] = text;
            assert!(accepts(&without_transcript));
        }
        let mut outcome_only = original.clone();
        outcome_only.as_object_mut().unwrap().remove("text");
        assert!(accepts(&outcome_only));
        outcome_only.as_object_mut().unwrap().remove("outcome");
        assert!(!accepts(&outcome_only));

        let mut audio_only = original.clone();
        audio_only.as_object_mut().unwrap().remove("text");
        audio_only.as_object_mut().unwrap().remove("outcome");
        audio_only["audio"] = json!({
            "artifact_id": "60000000-0000-4000-8000-000000000001",
            "length": 1,
            "sha256": "0".repeat(64),
            "media_type": "audio/mp4",
        });
        assert!(accepts(&audio_only));
    }
}
