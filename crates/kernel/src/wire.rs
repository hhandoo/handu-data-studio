//! The Jupyter wire format (messaging protocol 5.3): frames
//! `[identities…, "<IDS|MSG>", signature, header, parent_header, metadata,
//! content, buffers…]`, signed with HMAC-SHA256 over the four JSON frames.
//! Messages whose signature does not verify are refused.

use bytes::Bytes;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Map, Value, json};
use sha2::Sha256;

use crate::error::{KernelError, KernelResult};

pub const DELIMITER: &[u8] = b"<IDS|MSG>";
pub const PROTOCOL_VERSION: &str = "5.3";

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub header: Value,
    pub parent_header: Value,
    pub metadata: Value,
    pub content: Value,
    pub buffers: Vec<Bytes>,
}

impl Message {
    /// A new request from this client.
    pub fn new(session: &str, msg_type: &str, content: Value) -> Self {
        Self {
            header: json!({
                "msg_id": uuid::Uuid::new_v4().simple().to_string(),
                "session": session,
                "username": "hds",
                "date": chrono::Utc::now().to_rfc3339(),
                "msg_type": msg_type,
                "version": PROTOCOL_VERSION,
            }),
            parent_header: Value::Object(Map::new()),
            metadata: Value::Object(Map::new()),
            content,
            buffers: Vec::new(),
        }
    }

    /// A reply to `parent` (used for `input_reply`).
    pub fn reply_to(parent: &Message, session: &str, msg_type: &str, content: Value) -> Self {
        let mut m = Self::new(session, msg_type, content);
        m.parent_header = parent.header.clone();
        m
    }

    pub fn msg_id(&self) -> &str {
        self.header
            .get("msg_id")
            .and_then(Value::as_str)
            .unwrap_or("")
    }

    pub fn msg_type(&self) -> &str {
        self.header
            .get("msg_type")
            .and_then(Value::as_str)
            .unwrap_or("")
    }

    pub fn parent_id(&self) -> &str {
        self.parent_header
            .get("msg_id")
            .and_then(Value::as_str)
            .unwrap_or("")
    }
}

/// Signs and checks messages with the connection key.
#[derive(Clone)]
pub struct Signer {
    key: Vec<u8>,
}

impl Signer {
    pub fn new(key: &str) -> Self {
        Self {
            key: key.as_bytes().to_vec(),
        }
    }

    fn mac(&self, parts: &[&[u8]]) -> KernelResult<Hmac<Sha256>> {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&self.key)
            .map_err(|e| KernelError::Protocol(format!("signing key: {e}")))?;
        for p in parts {
            mac.update(p);
        }
        Ok(mac)
    }

    pub fn sign(&self, parts: &[&[u8]]) -> KernelResult<String> {
        Ok(hex::encode(self.mac(parts)?.finalize().into_bytes()))
    }

    /// Constant-time check of a hex signature.
    pub fn verify(&self, parts: &[&[u8]], signature: &[u8]) -> KernelResult<()> {
        let sig = hex::decode(signature)
            .map_err(|_| KernelError::Protocol("a message has a malformed signature".into()))?;
        self.mac(parts)?
            .verify_slice(&sig)
            .map_err(|_| KernelError::Protocol("a message has an invalid signature".into()))
    }
}

/// The frames of `msg`, with no routing identities (DEALER sockets add none).
pub fn encode(msg: &Message, signer: &Signer) -> KernelResult<Vec<Bytes>> {
    let enc = |v: &Value| -> KernelResult<Vec<u8>> {
        serde_json::to_vec(v).map_err(|e| KernelError::Protocol(e.to_string()))
    };
    let header = enc(&msg.header)?;
    let parent = enc(&msg.parent_header)?;
    let metadata = enc(&msg.metadata)?;
    let content = enc(&msg.content)?;
    let sig = signer.sign(&[&header, &parent, &metadata, &content])?;
    let mut frames = vec![
        Bytes::from_static(DELIMITER),
        Bytes::from(sig.into_bytes()),
        Bytes::from(header),
        Bytes::from(parent),
        Bytes::from(metadata),
        Bytes::from(content),
    ];
    frames.extend(msg.buffers.iter().cloned());
    Ok(frames)
}

/// Parse frames received from the kernel, skipping identities or a topic
/// before the delimiter, and verify the signature.
pub fn decode(frames: &[Bytes], signer: &Signer) -> KernelResult<Message> {
    let at = frames
        .iter()
        .position(|f| f.as_ref() == DELIMITER)
        .ok_or_else(|| KernelError::Protocol("a message has no delimiter".into()))?;
    let rest = &frames[at + 1..];
    if rest.len() < 5 {
        return Err(KernelError::Protocol("a message is incomplete".into()));
    }
    signer.verify(&[&rest[1], &rest[2], &rest[3], &rest[4]], &rest[0])?;
    let dec = |b: &Bytes| -> KernelResult<Value> {
        serde_json::from_slice(b).map_err(|e| KernelError::Protocol(e.to_string()))
    };
    Ok(Message {
        header: dec(&rest[1])?,
        parent_header: dec(&rest[2])?,
        metadata: dec(&rest[3])?,
        content: dec(&rest[4])?,
        buffers: rest[5..].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_tampering() {
        let s = Signer::new("secret");
        let m = Message::new("sess", "execute_request", json!({"code": "1+1"}));
        let mut frames = encode(&m, &s).expect("encode");
        // A topic or identity before the delimiter is skipped.
        frames.insert(0, Bytes::from_static(b"kernel.x.status"));
        let back = decode(&frames, &s).expect("decode");
        assert_eq!(back, m);
        assert_eq!(back.msg_type(), "execute_request");

        // Another key, or changed content, is refused.
        assert!(decode(&frames, &Signer::new("other")).is_err());
        let mut changed = frames.clone();
        changed[6] = Bytes::from_static(br#"{"code":"import os"}"#);
        assert!(decode(&changed, &s).is_err());
        assert!(decode(&frames[..4], &s).is_err());
    }

    #[test]
    fn known_signature() {
        // HMAC-SHA256("key", "The quick brown fox jumps over the lazy dog").
        let s = Signer::new("key");
        assert_eq!(
            s.sign(&[b"The quick brown fox ", b"jumps over the lazy dog"])
                .expect("sign"),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
    }
}
