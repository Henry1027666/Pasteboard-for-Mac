use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HISTORY_LIMIT: usize = 50;
pub const MAX_CAPTURE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_STORAGE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Text,
    Link,
    File,
    Image,
    RichText,
    Other,
}

impl EntryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "文本",
            Self::Link => "链接",
            Self::File => "文件",
            Self::Image => "图片",
            Self::RichText => "富文本",
            Self::Other => "内容",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredRepresentation {
    pub type_name: String,
    pub object: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredItem {
    pub representations: Vec<StoredRepresentation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub created_at: u64,
    #[serde(default)]
    pub first_copied_at: u64,
    #[serde(default)]
    pub copy_count: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub pin_key: Option<String>,
    pub source_name: Option<String>,
    pub source_bundle: Option<String>,
    pub title: String,
    pub kind: EntryKind,
    pub size: u64,
    pub items: Vec<StoredItem>,
    pub thumbnail: Option<String>,
    pub image_width: Option<u64>,
    pub image_height: Option<u64>,
}

impl Entry {
    pub fn first_copy_time(&self) -> u64 {
        if self.first_copied_at == 0 {
            self.created_at
        } else {
            self.first_copied_at
        }
    }

    pub fn times_copied(&self) -> u64 {
        self.copy_count.max(1)
    }
}

#[derive(Debug)]
pub struct CapturedItem {
    pub representations: Vec<CapturedRepresentation>,
}

#[derive(Debug)]
pub struct CapturedRepresentation {
    pub type_name: String,
    pub data: Vec<u8>,
}

#[derive(Debug)]
pub struct Capture {
    pub items: Vec<CapturedItem>,
    pub title: String,
    pub kind: EntryKind,
    pub source_name: Option<String>,
    pub source_bundle: Option<String>,
    pub created_at: u64,
    pub total_size: usize,
}

#[derive(Debug)]
pub enum PrepareResult {
    New(Box<Entry>),
    Duplicate(String),
    Empty,
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn normalize_text(value: &str, limit: usize) -> String {
    let characters: Vec<char> = value
        .chars()
        .take(limit)
        .map(|character| match character {
            '\n' | '\r' => '⏎',
            '\t' => '⇥',
            character if character.is_whitespace() => ' ',
            character => character,
        })
        .collect();
    let leading_spaces = characters
        .iter()
        .take_while(|character| **character == ' ')
        .count();
    let trailing_spaces = characters
        .iter()
        .rev()
        .take_while(|character| **character == ' ')
        .count();
    let mut result: String = characters
        .iter()
        .enumerate()
        .map(|(index, character)| {
            if *character == ' '
                && (index < leading_spaces || index >= characters.len() - trailing_spaces)
            {
                '·'
            } else {
                *character
            }
        })
        .collect();
    if value.chars().count() > limit {
        result.push('…');
    }
    result
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 10.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maccy_titles_show_special_characters_and_limit_length() {
        assert_eq!(
            normalize_text("  hello\n\n world  ", 100),
            "··hello⏎⏎ world··"
        );
        assert_eq!(normalize_text("hello\tworld", 100), "hello⇥world");
        assert_eq!(normalize_text("abcdefgh", 4), "abcd…");
    }

    #[test]
    fn formats_byte_sizes() {
        assert_eq!(format_bytes(12), "12 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(10 * 1024 * 1024), "10 MB");
    }
}
