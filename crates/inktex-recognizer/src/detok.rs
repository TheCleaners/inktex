//! Token ids back to text, for byte-level BPE tokenizers (GPT-2/RoBERTa
//! style) stored in Hugging Face's `tokenizer.json`.
//!
//! Decoding needs only the vocabulary and the inverse of the byte-to-unicode
//! map, so the `tokenizers` library is not required.

use std::collections::HashMap;

use serde::Deserialize;

use crate::Error;

pub struct Detokenizer {
    /// Indexed by id; `None` for ids not in the vocabulary.
    tokens: Vec<Option<Token>>,
    unicode_to_byte: HashMap<char, u8>,
}

#[derive(Clone, Debug)]
enum Token {
    /// Byte-level BPE text, mapped back through the byte table.
    Bpe(String),
    /// An added token: literal UTF-8.
    Added(String),
    /// Never part of the output (`<s>`, `</s>`, `<pad>`, …).
    Special,
}

#[derive(Deserialize)]
struct TokenizerJson {
    added_tokens: Vec<AddedToken>,
    model: ModelJson,
}

#[derive(Deserialize)]
struct AddedToken {
    id: u32,
    content: String,
    #[serde(default)]
    special: bool,
}

#[derive(Deserialize)]
struct ModelJson {
    #[serde(rename = "type")]
    kind: String,
    vocab: HashMap<String, u32>,
}

impl Detokenizer {
    pub fn from_json(json: &str) -> Result<Detokenizer, Error> {
        let t: TokenizerJson =
            serde_json::from_str(json).map_err(|e| Error::new(format!("tokenizer: {e}")))?;
        if t.model.kind != "BPE" {
            return Err(Error::new(format!(
                "tokenizer model {:?} is not byte-level BPE",
                t.model.kind
            )));
        }
        let max = t
            .model
            .vocab
            .values()
            .chain(t.added_tokens.iter().map(|a| &a.id))
            .copied()
            .max()
            .unwrap_or(0);
        let mut tokens = vec![None; max as usize + 1];
        for (text, id) in t.model.vocab {
            tokens[id as usize] = Some(Token::Bpe(text));
        }
        for a in t.added_tokens {
            tokens[a.id as usize] = Some(if a.special {
                Token::Special
            } else {
                Token::Added(a.content)
            });
        }
        Ok(Detokenizer {
            tokens,
            unicode_to_byte: bytes_to_unicode()
                .into_iter()
                .map(|(b, c)| (c, b))
                .collect(),
        })
    }

    /// The text for `ids`; unknown ids and special tokens are skipped.
    pub fn decode(&self, ids: &[i64]) -> String {
        let mut bytes: Vec<u8> = Vec::new();
        for &id in ids {
            let Some(Some(token)) = usize::try_from(id).ok().and_then(|i| self.tokens.get(i))
            else {
                continue;
            };
            match token {
                Token::Bpe(text) => bytes.extend(
                    text.chars()
                        .filter_map(|c| self.unicode_to_byte.get(&c).copied()),
                ),
                Token::Added(text) => bytes.extend_from_slice(text.as_bytes()),
                Token::Special => {}
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// GPT-2's reversible byte → printable character table.
fn bytes_to_unicode() -> Vec<(u8, char)> {
    let printable = |b: u8| matches!(b, b'!'..=b'~' | 0xA1..=0xAC | 0xAE..=0xFF);
    let mut n = 0u32;
    (0..=255u8)
        .map(|b| {
            if printable(b) {
                (b, char::from(b))
            } else {
                let c = char::from_u32(256 + n).expect("valid code point");
                n += 1;
                (b, c)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{
        "added_tokens": [
            {"id": 0, "content": "<s>", "special": true},
            {"id": 2, "content": "</s>", "special": true},
            {"id": 6, "content": "不", "special": false}
        ],
        "model": {"type": "BPE", "vocab": {
            "\\frac": 3, "{": 4, "Ġx": 5, "Ã©": 7
        }}
    }"#;

    #[test]
    fn byte_table_is_a_bijection() {
        let t = bytes_to_unicode();
        assert_eq!(t.len(), 256);
        let mut chars: Vec<char> = t.iter().map(|&(_, c)| c).collect();
        chars.sort();
        chars.dedup();
        assert_eq!(chars.len(), 256);
        assert_eq!(t[b' ' as usize].1, 'Ġ');
    }

    #[test]
    fn decodes() {
        let d = Detokenizer::from_json(JSON).unwrap();
        assert_eq!(d.decode(&[0, 3, 4, 5, 2]), "\\frac{ x");
        // Multi-byte UTF-8 through the byte table, and added tokens as-is.
        assert_eq!(d.decode(&[7, 6]), "é不");
        // Unknown and negative ids are skipped.
        assert_eq!(d.decode(&[99, -1, 4]), "{");
    }

    #[test]
    fn rejects_other_models() {
        let wordpiece = JSON.replace("\"BPE\"", "\"WordPiece\"");
        assert!(Detokenizer::from_json(&wordpiece).is_err());
    }
}
