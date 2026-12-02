use crate::{FUEL_MODEL_VERSION, Limits, SEMANTIC_VERSION, Signature, WordVersionId};
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};

const FORMAT: &str = "ff-dictionary";
const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotError {
    SizeLimit,
    InvalidFormat,
    UnsupportedVersion,
    TrustedHashMismatch,
    ContentHashMismatch,
    InvalidDictionary,
    VerificationFailed,
    EncodingFailed,
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SizeLimit => "snapshot exceeds a configured resource limit",
            Self::InvalidFormat => "snapshot is not a supported dictionary envelope",
            Self::UnsupportedVersion => "snapshot uses unsupported schema or language versions",
            Self::TrustedHashMismatch => "snapshot bytes do not match the expected SHA-256",
            Self::ContentHashMismatch => "snapshot payload does not match its declared SHA-256",
            Self::InvalidDictionary => "snapshot contains inconsistent dictionary metadata",
            Self::VerificationFailed => "snapshot source failed dictionary verification",
            Self::EncodingFailed => "snapshot encoding failed",
        })
    }
}

impl std::error::Error for SnapshotError {}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SnapshotData {
    pub words: Vec<SnapshotWord>,
    #[serde(deserialize_with = "deserialize_latest")]
    pub latest: BTreeMap<String, WordVersionId>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SnapshotWord {
    pub id: WordVersionId,
    pub name: String,
    pub signature: Signature,
    pub dependencies: Vec<WordVersionId>,
    pub source: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    format: String,
    schema_version: u32,
    semantic_version: u32,
    fuel_model_version: u32,
    content_hash: String,
    payload: T,
}

fn deserialize_latest<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, WordVersionId>, D::Error> {
    struct Latest;

    impl<'de> Visitor<'de> for Latest {
        type Value = BTreeMap<String, WordVersionId>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a mapping of unique names to latest word IDs")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut latest = BTreeMap::new();
            while let Some((name, id)) = map.next_entry()? {
                if latest.insert(name, id).is_some() {
                    return Err(de::Error::custom("duplicate latest-word name"));
                }
            }
            Ok(latest)
        }
    }

    deserializer.deserialize_map(Latest)
}

/// SHA-256 of the complete snapshot bytes, encoded as lowercase hexadecimal.
pub fn snapshot_hash(input: &[u8]) -> String {
    format!("{:x}", Sha256::digest(input))
}

pub(crate) fn encode(data: &SnapshotData, limits: Limits) -> Result<Vec<u8>, SnapshotError> {
    validate(data, limits)?;
    let envelope = envelope(data, limits.snapshot_bytes)?;
    let mut output = Vec::new();
    write_json(&envelope, limits.snapshot_bytes, |bytes| {
        output.try_reserve(bytes.len()).map_err(io::Error::other)?;
        output.extend_from_slice(bytes);
        Ok(())
    })?;
    Ok(output)
}

pub(crate) fn decode(
    input: &[u8],
    trusted_hash: Option<&str>,
    limits: Limits,
) -> Result<SnapshotData, SnapshotError> {
    if input.len() > limits.snapshot_bytes {
        return Err(SnapshotError::SizeLimit);
    }
    if trusted_hash.is_some_and(|hash| hash != snapshot_hash(input)) {
        return Err(SnapshotError::TrustedHashMismatch);
    }
    let envelope: Envelope<SnapshotData> =
        serde_json::from_slice(input).map_err(|_| SnapshotError::InvalidFormat)?;
    if envelope.format != FORMAT {
        return Err(SnapshotError::InvalidFormat);
    }
    if envelope.schema_version != SCHEMA_VERSION
        || envelope.semantic_version != SEMANTIC_VERSION
        || envelope.fuel_model_version != FUEL_MODEL_VERSION
    {
        return Err(SnapshotError::UnsupportedVersion);
    }
    validate(&envelope.payload, limits)?;
    if envelope.content_hash != payload_hash(&envelope.payload, limits.snapshot_bytes)? {
        return Err(SnapshotError::ContentHashMismatch);
    }
    Ok(envelope.payload)
}

fn validate(data: &SnapshotData, limits: Limits) -> Result<(), SnapshotError> {
    if data.words.len() > limits.dictionary_versions
        || data.latest.len() > limits.dictionary_versions
    {
        return Err(SnapshotError::SizeLimit);
    }
    let mut derived_latest = BTreeMap::new();
    let mut source_bytes = 0usize;
    let mut dependencies = 0usize;
    for (index, word) in data.words.iter().enumerate() {
        source_bytes = source_bytes
            .checked_add(word.source.len())
            .ok_or(SnapshotError::SizeLimit)?;
        dependencies = dependencies
            .checked_add(word.dependencies.len())
            .ok_or(SnapshotError::SizeLimit)?;
        if source_bytes > limits.snapshot_bytes
            || word.source.len() > limits.source_bytes
            || word.name.len() > limits.source_bytes
            || word.signature.inputs.len() > limits.type_stack
            || word.signature.outputs.len() > limits.type_stack
            || word.dependencies.len() > limits.operations
            || dependencies > limits.dictionary_operations
        {
            return Err(SnapshotError::SizeLimit);
        }
        if word.id != index
            || word.name.is_empty()
            || !word.name.bytes().all(|byte| byte.is_ascii_graphic())
            || word.source.is_empty()
            || word.dependencies.last().is_some_and(|&id| id > index)
            || !word.dependencies.windows(2).all(|pair| pair[0] < pair[1])
        {
            return Err(SnapshotError::InvalidDictionary);
        }
        derived_latest.insert(word.name.as_str(), word.id);
    }

    let latest = data.latest.iter().map(|(name, id)| (name.as_str(), id));
    if !latest.eq(derived_latest.iter().map(|(name, id)| (*name, id))) {
        return Err(SnapshotError::InvalidDictionary);
    }
    Ok(())
}

fn envelope(
    data: &SnapshotData,
    byte_limit: usize,
) -> Result<Envelope<&SnapshotData>, SnapshotError> {
    Ok(Envelope {
        format: FORMAT.to_owned(),
        schema_version: SCHEMA_VERSION,
        semantic_version: SEMANTIC_VERSION,
        fuel_model_version: FUEL_MODEL_VERSION,
        content_hash: payload_hash(data, byte_limit)?,
        payload: data,
    })
}

fn payload_hash(data: &SnapshotData, byte_limit: usize) -> Result<String, SnapshotError> {
    let mut hash = Sha256::new();
    write_json(data, byte_limit, |bytes| {
        hash.update(bytes);
        Ok(())
    })?;
    Ok(format!("{:x}", hash.finalize()))
}

struct CappedWriter<F> {
    sink: F,
    remaining: usize,
    exceeded: bool,
}

impl<F: FnMut(&[u8]) -> io::Result<()>> Write for CappedWriter<F> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(remaining) = self.remaining.checked_sub(bytes.len()) else {
            self.exceeded = true;
            return Err(io::Error::other("snapshot exceeds byte limit"));
        };
        (self.sink)(bytes)?;
        self.remaining = remaining;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_json(
    value: &impl Serialize,
    byte_limit: usize,
    sink: impl FnMut(&[u8]) -> io::Result<()>,
) -> Result<(), SnapshotError> {
    let mut writer = CappedWriter {
        sink,
        remaining: byte_limit,
        exceeded: false,
    };
    serde_json::to_writer(&mut writer, value).map_err(|_| {
        if writer.exceeded {
            SnapshotError::SizeLimit
        } else {
            SnapshotError::EncodingFailed
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Type;

    fn data() -> SnapshotData {
        let words = [
            ("num", ": num ( -- i64 ) 7 ;", vec![]),
            ("caller", ": caller ( -- i64 ) num ;", vec![0]),
            ("num", ": num ( -- i64 ) 8 ;", vec![]),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, (name, source, dependencies))| SnapshotWord {
            id,
            name: name.to_owned(),
            signature: Signature {
                inputs: Vec::new(),
                outputs: vec![Type::I64],
            },
            dependencies,
            source: source.to_owned(),
        })
        .collect();
        SnapshotData {
            words,
            latest: BTreeMap::from([("caller".to_owned(), 1), ("num".to_owned(), 2)]),
        }
    }

    #[test]
    fn round_trip_preserves_old_dependencies_and_latest_names() {
        let data = data();
        let limits = Limits::default();
        let bytes = encode(&data, limits).unwrap();
        let digest = snapshot_hash(&bytes);
        assert_eq!(bytes, encode(&data, limits).unwrap());
        assert_eq!(decode(&bytes, Some(&digest), limits), Ok(data));
        assert_eq!(
            decode(&bytes, Some(&snapshot_hash(b"other bytes")), limits),
            Err(SnapshotError::TrustedHashMismatch)
        );
    }

    #[test]
    fn validates_dictionary_even_with_a_valid_content_hash() {
        let limits = Limits::default();
        let mut data = data();
        for dependencies in [vec![2], vec![0, 0], vec![1, 0]] {
            data.words[1].dependencies = dependencies;
            let bytes =
                serde_json::to_vec(&envelope(&data, limits.snapshot_bytes).unwrap()).unwrap();
            assert_eq!(
                decode(&bytes, None, limits),
                Err(SnapshotError::InvalidDictionary)
            );
        }
        data.words[1].dependencies = vec![0];
        data.latest.insert("num".to_owned(), 0);
        let bytes = serde_json::to_vec(&envelope(&data, limits.snapshot_bytes).unwrap()).unwrap();
        assert_eq!(
            decode(&bytes, None, limits),
            Err(SnapshotError::InvalidDictionary)
        );
        data.latest.insert("num".to_owned(), 2);
        data.words[2].id = 0;
        assert_eq!(encode(&data, limits), Err(SnapshotError::InvalidDictionary));
    }

    #[test]
    fn rejects_incompatible_or_altered_envelopes() {
        let limits = Limits::default();
        let mut json =
            serde_json::to_value(envelope(&data(), limits.snapshot_bytes).unwrap()).unwrap();
        json["payload"]["words"][0]["source"] = ": num ( -- i64 ) 4 ;".into();
        let bytes = serde_json::to_vec(&json).unwrap();
        assert_eq!(
            decode(&bytes, None, limits),
            Err(SnapshotError::ContentHashMismatch)
        );
        json["fuel_model_version"] = (FUEL_MODEL_VERSION + 1).into();
        let bytes = serde_json::to_vec(&json).unwrap();
        assert_eq!(
            decode(&bytes, None, limits),
            Err(SnapshotError::UnsupportedVersion)
        );
        json["native_code"] = vec![0, 1, 2].into();
        let bytes = serde_json::to_vec(&json).unwrap();
        assert_eq!(
            decode(&bytes, None, limits),
            Err(SnapshotError::InvalidFormat)
        );
        assert_eq!(
            decode(b"\0asm\x01\x00\x00\x00", None, limits),
            Err(SnapshotError::InvalidFormat)
        );
    }

    #[test]
    fn rejects_duplicates_and_honors_the_complete_envelope_byte_limit() {
        let limits = Limits::default();
        let data = data();
        let bytes = encode(&data, limits).unwrap();
        let duplicate = std::str::from_utf8(&bytes)
            .unwrap()
            .replace(r#""num":2"#, r#""num":0,"num":2"#);
        assert_eq!(
            decode(duplicate.as_bytes(), None, limits),
            Err(SnapshotError::InvalidFormat)
        );
        let limits = Limits {
            snapshot_bytes: bytes.len() - 1,
            ..limits
        };
        assert_eq!(encode(&data, limits), Err(SnapshotError::SizeLimit));
        assert_eq!(decode(&bytes, None, limits), Err(SnapshotError::SizeLimit));
    }
}
