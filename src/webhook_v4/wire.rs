use super::{Failure, Features};
use crate::enterprise_auth::{valid_hash, valid_uuid};
use anyhow::{Result, ensure};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::value::RawValue;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

pub(crate) const MAX_MILLIS: u64 = 9_007_199_254_740_991;
pub(crate) const MAX_ID: u32 = 2_147_483_647;

// Keep the decimal lexeme: binary floating-point aliases distinct upper-range offsets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Seconds(pub(crate) u64);
impl<'de> Deserialize<'de> for Seconds {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let raw = Box::<RawValue>::deserialize(d)?;
        let value = decimal_millis(raw.get())
            .ok_or_else(|| de::Error::custom("seconds must be nonnegative exact milliseconds"))?;
        Ok(Self(value))
    }
}
impl Serialize for Seconds {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let raw = RawValue::from_string(format!("{}.{:03}", self.0 / 1000, self.0 % 1000))
            .map_err(serde::ser::Error::custom)?;
        raw.serialize(s)
    }
}
fn decimal_millis(raw: &str) -> Option<u64> {
    let (mantissa, exponent) = match raw.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i32>().ok()?),
        None => (raw, 0),
    };
    if exponent.unsigned_abs() > 1000 {
        return None;
    }
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty()
        || (whole.len() > 1 && whole.starts_with('0'))
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut digits = String::with_capacity(whole.len() + fraction.len());
    digits.push_str(whole);
    digits.push_str(fraction);
    if digits.bytes().all(|b| b == b'0') {
        return Some(0);
    }
    let mut shift = 3i32
        .checked_add(exponent)?
        .checked_sub(i32::try_from(fraction.len()).ok()?)?;
    while shift < 0 {
        if digits.pop()? != '0' {
            return None;
        }
        shift += 1;
    }
    let mut millis: u64 = digits.parse().ok()?;
    if millis == 0 {
        return Some(0);
    }
    if shift > 16 {
        return None;
    }
    for _ in 0..shift {
        millis = millis.checked_mul(10)?;
    }
    (millis <= MAX_MILLIS).then_some(millis)
}

struct Object<T>(T);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Visitor<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Visitor<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<M: de::MapAccess<'de>>(
                self,
                map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(Visitor(std::marker::PhantomData))
    }
}
fn optional_object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    Object::<T>::deserialize(d).map(|Object(v)| Some(v))
}
fn object_vec<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    Vec::<Object<T>>::deserialize(d).map(|v| v.into_iter().map(|Object(v)| v).collect())
}
fn optional_turns<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Vec<Turn>>, D::Error> {
    object_vec(d).map(Some)
}
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
fn registry<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<BTreeMap<String, String>, D::Error> {
    struct Visitor;
    impl<'de> de::Visitor<'de> for Visitor {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("distinct canonical speaker keys")
        }
        fn visit_map<M: de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> std::result::Result<Self::Value, M::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, String>()? {
                if positive_id(&key).is_none() || out.insert(key, value).is_some() {
                    return Err(de::Error::custom("invalid/duplicate speaker key"));
                }
            }
            Ok(out)
        }
    }
    d.deserialize_map(Visitor)
}
fn optional_registry<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<BTreeMap<String, String>>, D::Error> {
    registry(d).map(Some)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Field<T> {
    #[default]
    Missing,
    Null,
    Value(T),
}
impl<T> Field<T> {
    pub(crate) fn supplied(&self) -> bool {
        !matches!(self, Self::Missing)
    }
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Field<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Option::<T>::deserialize(d).map(|v| v.map_or(Self::Null, Self::Value))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Turn {
    pub(crate) start: Seconds,
    pub(crate) end: Seconds,
    // Required nullable, not a missing-field default.
    #[serde(deserialize_with = "required_speaker")]
    pub(crate) speaker: Option<u32>,
    pub(crate) text: String,
}
fn required_speaker<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<u32>, D::Error> {
    Option::deserialize(d)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Action {
    pub(crate) id: u32,
    pub(crate) text: String,
    pub(crate) completed: bool,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Notes {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) title: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) summary: Option<String>,
    #[serde(
        default,
        deserialize_with = "optional_actions",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) action_items: Option<Vec<Action>>,
}
fn optional_actions<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Vec<Action>>, D::Error> {
    object_vec(d).map(Some)
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sale {
    pub(crate) completed: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) amount: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) currency: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Extensions {
    #[serde(
        rename = "business.sales",
        default,
        deserialize_with = "optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) sales: Option<Sale>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    pub(crate) version: u8,
    pub(crate) event_id: String,
    pub(crate) session_id: String,
    pub(crate) revision: u32,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) recorded_at: Option<String>,
    pub(crate) duration_seconds: Seconds,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) languages: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) speaker_count: Option<u32>,
    #[serde(
        default,
        deserialize_with = "optional_registry",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) speakers: Option<BTreeMap<String, String>>,
    #[serde(
        default,
        deserialize_with = "optional_turns",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) transcript: Option<Vec<Turn>>,
    #[serde(
        default,
        deserialize_with = "optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) notes: Option<Notes>,
    #[serde(
        default,
        deserialize_with = "optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) extensions: Option<Extensions>,
}

macro_rules! meta {
    ($name:ident {$($field:ident:$ty:ty),*$(,)?}) => {
        #[derive(Debug,Deserialize)] #[serde(deny_unknown_fields)]
        pub(crate) struct $name { pub(crate) event_id:String,pub(crate) revision:u32,$(pub(crate) $field:$ty),* }
    };
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TranscriptPatch {
    pub(crate) event_id: String,
    pub(crate) revision: u32,
    #[serde(deserialize_with = "object_vec")]
    pub(crate) transcript: Vec<Turn>,
    #[serde(default, deserialize_with = "optional_registry")]
    pub(crate) speakers: Option<BTreeMap<String, String>>,
    #[serde(default, deserialize_with = "present")]
    pub(crate) speaker_count: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    pub(crate) languages: Option<Vec<String>>,
}
meta!(SpeakerPatch { name: String });
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NotesPatch {
    pub(crate) event_id: String,
    pub(crate) revision: u32,
    #[serde(default)]
    pub(crate) title: Field<String>,
    #[serde(default)]
    pub(crate) summary: Field<String>,
}
meta!(ActionAdd {
    id: u32,
    text: String,
    completed: bool
});
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActionPatch {
    pub(crate) event_id: String,
    pub(crate) revision: u32,
    #[serde(default, deserialize_with = "present")]
    pub(crate) text: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub(crate) completed: Option<bool>,
}
meta!(ActionRemove {});
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SalePatch {
    pub(crate) event_id: String,
    pub(crate) revision: u32,
    #[serde(default)]
    pub(crate) completed: Field<bool>,
    #[serde(default)]
    pub(crate) amount: Field<String>,
    #[serde(default)]
    pub(crate) currency: Field<String>,
}
#[derive(Debug)]
pub(crate) enum Mutation {
    Create(Snapshot),
    Transcript(TranscriptPatch),
    Speaker(u32, SpeakerPatch),
    Notes(NotesPatch),
    ActionAdd(ActionAdd),
    ActionEdit(u32, ActionPatch),
    ActionRemove(u32, ActionRemove),
    Sale(SalePatch),
}
impl Mutation {
    pub(crate) fn event_id(&self) -> &str {
        match self {
            Self::Create(v) => &v.event_id,
            Self::Transcript(v) => &v.event_id,
            Self::Speaker(_, v) => &v.event_id,
            Self::Notes(v) => &v.event_id,
            Self::ActionAdd(v) => &v.event_id,
            Self::ActionEdit(_, v) => &v.event_id,
            Self::ActionRemove(_, v) => &v.event_id,
            Self::Sale(v) => &v.event_id,
        }
    }
    pub(crate) fn revision(&self) -> u32 {
        match self {
            Self::Create(v) => v.revision,
            Self::Transcript(v) => v.revision,
            Self::Speaker(_, v) => v.revision,
            Self::Notes(v) => v.revision,
            Self::ActionAdd(v) => v.revision,
            Self::ActionEdit(_, v) => v.revision,
            Self::ActionRemove(_, v) => v.revision,
            Self::Sale(v) => v.revision,
        }
    }
    pub(crate) fn required_features(&self) -> Features {
        let mut f = Features::default();
        match self {
            Self::Create(v) => {
                f.transcript = v.transcript.is_some()
                    || v.speakers.is_some()
                    || v.speaker_count.is_some()
                    || v.languages.is_some();
                if let Some(n) = &v.notes {
                    f.title = n.title.is_some();
                    f.summary = n.summary.is_some();
                    f.action_items = n.action_items.is_some();
                }
                f.sales = v.extensions.as_ref().is_some_and(|e| e.sales.is_some());
            }
            Self::Transcript(_) | Self::Speaker(_, _) => f.transcript = true,
            Self::Notes(v) => {
                f.title = v.title.supplied();
                f.summary = v.summary.supplied();
            }
            Self::ActionAdd(_) | Self::ActionEdit(_, _) | Self::ActionRemove(_, _) => {
                f.action_items = true
            }
            Self::Sale(_) => f.sales = true,
        }
        f
    }
    pub(crate) fn apply(
        self,
        current: Option<Snapshot>,
        high_water: u32,
    ) -> std::result::Result<(Snapshot, u32), Failure> {
        let event = self.event_id().to_owned();
        let revision = self.revision();
        let mut high_water = high_water;
        let mut next = match self {
            Self::Create(v) => {
                if current.is_some() {
                    return Err(Failure::Conflict);
                }
                high_water = v
                    .notes
                    .as_ref()
                    .and_then(|n| n.action_items.as_ref())
                    .map_or(0, |items| items.iter().map(|a| a.id).max().unwrap_or(0));
                v
            }
            change => {
                let mut v = current.ok_or(Failure::NotFound)?;
                match change {
                    Self::Transcript(p) => {
                        v.transcript = Some(p.transcript);
                        if p.speakers.is_some() {
                            v.speakers = p.speakers;
                        }
                        if p.speaker_count.is_some() {
                            v.speaker_count = p.speaker_count;
                        }
                        if p.languages.is_some() {
                            v.languages = p.languages;
                        }
                    }
                    Self::Speaker(id, p) => {
                        let key = id.to_string();
                        let known = v.speakers.as_ref().is_some_and(|r| r.contains_key(&key))
                            || v.transcript
                                .as_ref()
                                .is_some_and(|rows| rows.iter().any(|row| row.speaker == Some(id)));
                        if !known {
                            return Err(Failure::NotFound);
                        }
                        v.speakers
                            .get_or_insert_with(BTreeMap::new)
                            .insert(key, p.name);
                    }
                    Self::Notes(p) => {
                        let n = v.notes.get_or_insert_with(Notes::default);
                        apply_field(&mut n.title, p.title);
                        apply_field(&mut n.summary, p.summary);
                    }
                    Self::ActionAdd(p) => {
                        if p.id <= high_water {
                            return Err(Failure::Conflict);
                        }
                        high_water = p.id;
                        v.notes
                            .get_or_insert_with(Notes::default)
                            .action_items
                            .get_or_insert_with(Vec::new)
                            .push(Action {
                                id: p.id,
                                text: p.text,
                                completed: p.completed,
                            });
                    }
                    Self::ActionEdit(id, p) => {
                        let a = v
                            .notes
                            .as_mut()
                            .and_then(|n| n.action_items.as_mut())
                            .and_then(|items| items.iter_mut().find(|a| a.id == id))
                            .ok_or(Failure::NotFound)?;
                        if let Some(t) = p.text {
                            a.text = t;
                        }
                        if let Some(done) = p.completed {
                            a.completed = done;
                        }
                    }
                    Self::ActionRemove(id, _) => {
                        let items = v
                            .notes
                            .as_mut()
                            .and_then(|n| n.action_items.as_mut())
                            .ok_or(Failure::NotFound)?;
                        let index = items
                            .iter()
                            .position(|a| a.id == id)
                            .ok_or(Failure::NotFound)?;
                        items.remove(index);
                    }
                    Self::Sale(p) => {
                        if matches!(p.completed, Field::Null) {
                            v.extensions = None;
                        } else {
                            let sale =
                                &mut v.extensions.get_or_insert_with(Extensions::default).sales;
                            if sale.is_none() {
                                let Field::Value(completed) = p.completed else {
                                    return Err(Failure::Invalid);
                                };
                                *sale = Some(Sale {
                                    completed,
                                    amount: None,
                                    currency: None,
                                });
                            }
                            let s = sale.as_mut().unwrap();
                            if let Field::Value(done) = p.completed {
                                s.completed = done;
                            }
                            apply_field(&mut s.amount, p.amount);
                            apply_field(&mut s.currency, p.currency);
                        }
                    }
                    Self::Create(_) => unreachable!(),
                }
                v
            }
        };
        next.event_id = event;
        next.revision = revision;
        next.validate().map_err(|_| Failure::Invalid)?;
        Ok((next, high_water))
    }
}
fn apply_field<T>(target: &mut Option<T>, field: Field<T>) {
    match field {
        Field::Missing => {}
        Field::Null => *target = None,
        Field::Value(v) => *target = Some(v),
    }
}

impl Snapshot {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 4
                && valid_uuid(&self.event_id)
                && valid_uuid(&self.session_id)
                && valid_revision(self.revision),
            "invalid V4 identifiers"
        );
        ensure!(
            self.recorded_at
                .as_ref()
                .is_none_or(|t| time::OffsetDateTime::parse(
                    t,
                    &time::format_description::well_known::Rfc3339
                )
                .is_ok()),
            "invalid recorded_at"
        );
        ensure!(
            self.duration_seconds.0 <= MAX_MILLIS,
            "duration out of range"
        );
        let mut ids = BTreeSet::new();
        let mut prior = 0;
        if let Some(turns) = &self.transcript {
            for t in turns {
                ensure!(
                    t.start.0 >= prior && t.start < t.end && t.end <= self.duration_seconds,
                    "invalid transcript timing"
                );
                prior = t.start.0;
                if let Some(id) = t.speaker {
                    ensure!(valid_numeric_id(id), "invalid speaker");
                    ids.insert(id);
                }
            }
        }
        if let Some(registry) = &self.speakers {
            for (key, label) in registry {
                ids.insert(positive_id(key).ok_or_else(|| anyhow::anyhow!("invalid speaker key"))?);
                ensure!(!label.trim().is_empty(), "empty speaker label");
            }
        }
        ensure!(
            self.speaker_count
                .is_none_or(|count| count <= MAX_ID && u64::from(count) >= ids.len() as u64),
            "speaker count mismatch"
        );
        if let Some(languages) = &self.languages {
            let mut distinct = BTreeSet::new();
            for language in languages {
                ensure!(
                    !language.is_empty()
                        && language.len() <= 64
                        && language
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                        && distinct.insert(language),
                    "invalid language hint"
                );
            }
        }
        if let Some(items) = self.notes.as_ref().and_then(|n| n.action_items.as_ref()) {
            let mut actions = BTreeSet::new();
            for a in items {
                ensure!(
                    valid_numeric_id(a.id) && actions.insert(a.id),
                    "invalid action ID"
                );
            }
        }
        if let Some(sale) = self.extensions.as_ref().and_then(|e| e.sales.as_ref()) {
            sale.validate()?;
        }
        Ok(())
    }
}
impl Sale {
    fn validate(&self) -> Result<()> {
        match (&self.amount, &self.currency) {
            (None, None) => Ok(()),
            (Some(amount), Some(currency)) => {
                ensure!(
                    self.completed
                        && valid_amount(amount)
                        && currency.len() == 3
                        && currency.bytes().all(|b| b.is_ascii_uppercase()),
                    "invalid sale amount/currency"
                );
                Ok(())
            }
            _ => anyhow::bail!("amount and currency must occur together"),
        }
    }
}
fn valid_amount(value: &str) -> bool {
    let (whole, fraction) = value
        .split_once('.')
        .map_or((value, None), |(a, b)| (a, Some(b)));
    !whole.is_empty()
        && whole.len() <= 19
        && !(whole.len() > 1 && whole.starts_with('0'))
        && whole.bytes().all(|b| b.is_ascii_digit())
        && fraction
            .is_none_or(|f| !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()))
}
fn valid_numeric_id(id: u32) -> bool {
    (1..=MAX_ID).contains(&id)
}
fn valid_revision(id: u32) -> bool {
    valid_numeric_id(id)
}
pub(crate) fn positive_id(value: &str) -> Option<u32> {
    let id = value.parse().ok()?;
    (valid_numeric_id(id) && id.to_string() == value).then_some(id)
}
fn chunk_index(value: &str) -> Option<u64> {
    let id = value.parse::<u64>().ok()?;
    (id.to_string() == value).then_some(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Check,
    Create,
    Transcript,
    Speaker(u32),
    Notes,
    ActionAdd,
    ActionEdit(u32),
    ActionRemove(u32),
    Sale,
    AudioInit,
    AudioStatus,
    AudioChunk(u64),
    AudioComplete,
}
#[derive(Clone, Debug)]
pub(crate) struct Operation {
    pub(crate) kind: Kind,
    pub(crate) session_id: Option<String>,
    pub(crate) method: String,
    pub(crate) path: String,
}
impl Operation {
    pub(crate) fn parse(method: &str, path: &str) -> Option<Self> {
        let mut parts = [""; 8];
        let mut count = 0;
        for part in path.split('/') {
            if count == parts.len() {
                return None;
            }
            parts[count] = part;
            count += 1;
        }
        let parts = &parts[..count];
        let kind = match (method, parts) {
            ("POST", ["", "v4", "check"]) => Kind::Check,
            ("POST", ["", "v4", "sessions"]) => Kind::Create,
            (_, ["", "v4", "sessions", session, ..]) if !valid_uuid(session) => return None,
            ("PUT", ["", "v4", "sessions", _, "transcript"]) => Kind::Transcript,
            ("PATCH", ["", "v4", "sessions", _, "speakers", id]) => Kind::Speaker(positive_id(id)?),
            ("PATCH", ["", "v4", "sessions", _, "notes"]) => Kind::Notes,
            ("POST", ["", "v4", "sessions", _, "notes", "action-items"]) => Kind::ActionAdd,
            ("PATCH", ["", "v4", "sessions", _, "notes", "action-items", id]) => {
                Kind::ActionEdit(positive_id(id)?)
            }
            ("DELETE", ["", "v4", "sessions", _, "notes", "action-items", id]) => {
                Kind::ActionRemove(positive_id(id)?)
            }
            ("PATCH", ["", "v4", "sessions", _, "extensions", "business.sales"]) => Kind::Sale,
            ("POST", ["", "v4", "sessions", _, "audio"]) => Kind::AudioInit,
            ("GET", ["", "v4", "sessions", _, "audio"]) => Kind::AudioStatus,
            ("PUT", ["", "v4", "sessions", _, "audio", "chunks", index]) => {
                Kind::AudioChunk(chunk_index(index)?)
            }
            ("POST", ["", "v4", "sessions", _, "audio", "complete"]) => Kind::AudioComplete,
            _ => return None,
        };
        let session_id = if matches!(kind, Kind::Create | Kind::Check) {
            None
        } else {
            Some(parts[3].to_owned())
        };
        Some(Self {
            kind,
            session_id,
            method: method.into(),
            path: path.into(),
        })
    }
    pub(crate) fn audio(&self) -> bool {
        matches!(
            self.kind,
            Kind::AudioInit | Kind::AudioStatus | Kind::AudioChunk(_) | Kind::AudioComplete
        )
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct AudioDescriptor {
    pub(crate) artifact_id: String,
    pub(crate) length: u64,
    pub(crate) sha256: String,
    pub(crate) media_type: String,
}
#[derive(Debug)]
pub(crate) enum Payload {
    Metadata(Mutation),
    AudioInit(AudioDescriptor),
    Empty,
    Chunk,
}
impl Payload {
    pub(crate) fn parse(op: &Operation, raw: &[u8]) -> Result<Self> {
        fn object<T: for<'de> Deserialize<'de>>(raw: &[u8]) -> Result<T> {
            let Object(v) = serde_json::from_slice::<Object<T>>(raw)?;
            Ok(v)
        }
        let mutation = match op.kind {
            Kind::Check | Kind::AudioStatus | Kind::AudioComplete => {
                ensure!(raw.is_empty(), "unexpected body");
                return Ok(Self::Empty);
            }
            Kind::AudioChunk(_) => {
                ensure!(!raw.is_empty(), "empty chunk");
                return Ok(Self::Chunk);
            }
            Kind::AudioInit => {
                let v: AudioDescriptor = object(raw)?;
                ensure!(
                    valid_uuid(&v.artifact_id)
                        && v.length > 0
                        && valid_hash(&v.sha256)
                        && matches!(v.media_type.as_str(), "audio/mp4" | "audio/wav"),
                    "invalid audio descriptor"
                );
                return Ok(Self::AudioInit(v));
            }
            Kind::Create => {
                let v: Snapshot = object(raw)?;
                ensure!(v.revision == 1, "initial revision must be1");
                v.validate()?;
                Mutation::Create(v)
            }
            Kind::Transcript => Mutation::Transcript(object(raw)?),
            Kind::Speaker(id) => {
                let p: SpeakerPatch = object(raw)?;
                ensure!(!p.name.trim().is_empty(), "empty speaker label");
                Mutation::Speaker(id, p)
            }
            Kind::Notes => {
                let p: NotesPatch = object(raw)?;
                ensure!(
                    p.title.supplied() || p.summary.supplied(),
                    "empty notes patch"
                );
                Mutation::Notes(p)
            }
            Kind::ActionAdd => {
                let p: ActionAdd = object(raw)?;
                ensure!(valid_numeric_id(p.id), "invalid action ID");
                Mutation::ActionAdd(p)
            }
            Kind::ActionEdit(id) => {
                let p: ActionPatch = object(raw)?;
                ensure!(
                    p.text.is_some() || p.completed.is_some(),
                    "empty action patch"
                );
                Mutation::ActionEdit(id, p)
            }
            Kind::ActionRemove(id) => Mutation::ActionRemove(id, object(raw)?),
            Kind::Sale => {
                let p: SalePatch = object(raw)?;
                ensure!(
                    p.completed.supplied() || p.amount.supplied() || p.currency.supplied(),
                    "empty sale patch"
                );
                ensure!(
                    matches!((&p.amount, &p.currency), (Field::Null, Field::Null))
                        || (!matches!(p.amount, Field::Null) && !matches!(p.currency, Field::Null)),
                    "paired sale clear required"
                );
                ensure!(
                    !matches!(p.completed, Field::Null)
                        || matches!((&p.amount, &p.currency), (Field::Null, Field::Null)),
                    "sale removal requires three explicit nulls"
                );
                Mutation::Sale(p)
            }
        };
        ensure!(
            valid_uuid(mutation.event_id()) && valid_revision(mutation.revision()),
            "invalid metadata identity"
        );
        Ok(Self::Metadata(mutation))
    }
    pub(crate) fn identity<'a>(&'a self, op: &'a Operation) -> Option<(&'a str, &'a str)> {
        match self {
            Self::Metadata(Mutation::Create(v)) => Some((&v.session_id, &v.event_id)),
            Self::Metadata(v) => Some((op.session_id.as_deref()?, v.event_id())),
            Self::AudioInit(v) => Some((op.session_id.as_deref()?, &v.artifact_id)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;

pub(crate) fn features_object<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Features, D::Error> {
    Object::<Features>::deserialize(d).map(|Object(features)| features)
}
