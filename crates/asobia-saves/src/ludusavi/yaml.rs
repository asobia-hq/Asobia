//! Any YAML value as a small tree, read without ever failing on its shape.
//!
//! The manifest is read one game at a time: each game's value becomes a
//! [`Node`], `format` checks it, and the node is dropped. A wrong value then
//! costs one game, not the whole file, and memory never holds the tree of
//! the whole file (that is what made `yaml-rust2` four times hungrier).
//!
//! Two things are still errors for the whole file: text that is not YAML,
//! and a map key that is not plain text (a list or a map used as a key).

use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

/// One YAML value.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Node {
    /// `null`, `~`, or nothing after the colon.
    Null,
    Bool(bool),
    /// Whole numbers, negative ones included.
    Int(i128),
    /// Numbers with a fraction, and whole numbers too large for `Int`.
    Float,
    /// `!!binary` data. The manifest has none.
    Binary,
    Text(String),
    List(Vec<Node>),
    /// Entries in file order. Repeated keys are kept, so the reader can
    /// tell "listed twice" apart from "listed once".
    Map(Vec<(String, Node)>),
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Node, D::Error> {
        deserializer.deserialize_any(NodeVisitor)
    }
}

struct NodeVisitor;

impl<'de> Visitor<'de> for NodeVisitor {
    type Value = Node;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any YAML value")
    }

    fn visit_unit<E>(self) -> Result<Node, E> {
        Ok(Node::Null)
    }

    fn visit_none<E>(self) -> Result<Node, E> {
        Ok(Node::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Node, D::Error> {
        Node::deserialize(deserializer)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Node, E> {
        Ok(Node::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Node, E> {
        Ok(Node::Int(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Node, E> {
        Ok(Node::Int(value.into()))
    }

    fn visit_i128<E>(self, value: i128) -> Result<Node, E> {
        Ok(Node::Int(value))
    }

    fn visit_u128<E>(self, value: u128) -> Result<Node, E> {
        Ok(i128::try_from(value).map_or(Node::Float, Node::Int))
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Node, E> {
        Ok(Node::Float)
    }

    fn visit_str<E>(self, value: &str) -> Result<Node, E> {
        Ok(Node::Text(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Node, E> {
        Ok(Node::Text(value))
    }

    fn visit_bytes<E>(self, _value: &[u8]) -> Result<Node, E> {
        Ok(Node::Binary)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element::<Node>()? {
            items.push(item);
        }
        Ok(Node::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let mut entries = Vec::new();
        // Keys are read as text, not as `Node`: a key like `1942` must stay
        // the text "1942", and a game folder named `007` must keep its zeros.
        while let Some(key) = map.next_key::<String>()? {
            entries.push((key, map.next_value::<Node>()?));
        }
        Ok(Node::Map(entries))
    }
}
