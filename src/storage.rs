use crate::imaging::make_thumbnail;
use crate::model::{
    Capture, Entry, EntryKind, HISTORY_LIMIT, PrepareResult, StoredItem, StoredRepresentation,
};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Storage {
    root: PathBuf,
    objects: PathBuf,
    manifest: PathBuf,
}

impl Storage {
    pub fn new() -> Result<Self, String> {
        let home = std::env::var_os("HOME").ok_or("无法定位用户目录")?;
        let root = PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Pasteboard");
        let objects = root.join("objects");
        fs::create_dir_all(&objects).map_err(|error| format!("无法创建历史目录：{error}"))?;
        let manifest = root.join("manifest.json");
        Ok(Self {
            root,
            objects,
            manifest,
        })
    }

    #[cfg(test)]
    pub fn at(root: PathBuf) -> Result<Self, String> {
        let objects = root.join("objects");
        fs::create_dir_all(&objects).map_err(|error| error.to_string())?;
        let manifest = root.join("manifest.json");
        Ok(Self {
            root,
            objects,
            manifest,
        })
    }

    pub fn load(&self) -> Vec<Entry> {
        let Ok(bytes) = fs::read(&self.manifest) else {
            return Vec::new();
        };
        let mut entries: Vec<Entry> = match serde_json::from_slice(&bytes) {
            Ok(entries) => entries,
            Err(error) => {
                eprintln!("历史清单读取失败：{error}");
                return Vec::new();
            }
        };
        entries.truncate(HISTORY_LIMIT);
        entries
    }

    pub fn prepare(
        &self,
        capture: Capture,
        existing_ids: &[String],
    ) -> Result<PrepareResult, String> {
        if capture.items.is_empty() || capture.total_size == 0 {
            return Ok(PrepareResult::Empty);
        }
        let id = capture_id(&capture);
        if existing_ids.iter().any(|existing| existing == &id) {
            return Ok(PrepareResult::Duplicate(id));
        }

        let mut items = Vec::with_capacity(capture.items.len());
        let mut image_preview = None;
        for item in capture.items {
            let mut representations = Vec::with_capacity(item.representations.len());
            for representation in item.representations {
                let object = format!("{}.bin", blake3::hash(&representation.data).to_hex());
                if capture.kind == EntryKind::Image
                    && image_preview.is_none()
                    && is_image_type(&representation.type_name)
                {
                    image_preview = make_thumbnail(&representation.data);
                }
                self.write_object(&object, &representation.data)?;
                representations.push(StoredRepresentation {
                    type_name: representation.type_name,
                    object,
                    size: representation.data.len() as u64,
                });
            }
            items.push(StoredItem { representations });
        }

        let mut thumbnail = None;
        let mut image_width = None;
        let mut image_height = None;
        if let Some(preview) = image_preview {
            let name = format!("{}.png", blake3::hash(&preview.png).to_hex());
            self.write_object(&name, &preview.png)?;
            thumbnail = Some(name);
            image_width = Some(preview.width);
            image_height = Some(preview.height);
        }

        Ok(PrepareResult::New(Box::new(Entry {
            id,
            created_at: capture.created_at,
            first_copied_at: capture.created_at,
            copy_count: 1,
            pinned: false,
            pin_key: None,
            source_name: capture.source_name,
            source_bundle: capture.source_bundle,
            title: capture.title,
            kind: capture.kind,
            size: capture.total_size as u64,
            items,
            thumbnail,
            image_width,
            image_height,
        })))
    }

    pub fn persist(&self, entries: &[Entry]) -> Result<(), String> {
        let bytes = serde_json::to_vec(entries).map_err(|error| error.to_string())?;
        let temporary = self.root.join("manifest.tmp");
        let mut file = File::create(&temporary).map_err(|error| error.to_string())?;
        file.write_all(&bytes).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        fs::rename(&temporary, &self.manifest).map_err(|error| error.to_string())?;
        self.collect_garbage(entries)
    }

    pub fn read(&self, object: &str) -> Result<Vec<u8>, String> {
        let path = self.checked_object_path(object)?;
        fs::read(path).map_err(|error| format!("无法读取历史内容：{error}"))
    }

    pub fn read_prefix(&self, object: &str, limit: usize) -> Result<Vec<u8>, String> {
        let path = self.checked_object_path(object)?;
        let file = File::open(path).map_err(|error| format!("无法读取历史内容：{error}"))?;
        let mut bytes = Vec::with_capacity(limit.min(256 * 1024));
        file.take(limit as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("无法读取历史内容：{error}"))?;
        Ok(bytes)
    }

    pub fn object_path(&self, object: &str) -> Result<PathBuf, String> {
        self.checked_object_path(object)
    }

    pub fn image_path(&self, entry: &Entry) -> Option<PathBuf> {
        entry
            .items
            .iter()
            .flat_map(|item| &item.representations)
            .find(|representation| is_image_type(&representation.type_name))
            .and_then(|representation| self.object_path(&representation.object).ok())
    }

    fn checked_object_path(&self, object: &str) -> Result<PathBuf, String> {
        let path = Path::new(object);
        let stem = object
            .strip_suffix(".bin")
            .or_else(|| object.strip_suffix(".png"));
        if path.file_name().and_then(|name| name.to_str()) != Some(object)
            || stem.is_none_or(|stem| {
                stem.len() != 64 || !stem.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        {
            return Err("历史对象路径无效".into());
        }
        Ok(self.objects.join(object))
    }

    fn write_object(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let destination = self.checked_object_path(name)?;
        if destination.exists() {
            return Ok(());
        }
        let temporary = self.objects.join(format!(".{name}.tmp"));
        {
            let mut file = File::create(&temporary).map_err(|error| error.to_string())?;
            file.write_all(bytes).map_err(|error| error.to_string())?;
        }
        match fs::rename(&temporary, &destination) {
            Ok(()) => Ok(()),
            Err(_) if destination.exists() => {
                let _ = fs::remove_file(temporary);
                Ok(())
            }
            Err(error) => Err(format!("无法保存历史内容：{error}")),
        }
    }

    fn collect_garbage(&self, entries: &[Entry]) -> Result<(), String> {
        let mut retained = HashSet::new();
        for entry in entries {
            if let Some(thumbnail) = &entry.thumbnail {
                retained.insert(thumbnail.as_str());
            }
            for item in &entry.items {
                for representation in &item.representations {
                    retained.insert(representation.object.as_str());
                }
            }
        }
        for file in fs::read_dir(&self.objects).map_err(|error| error.to_string())? {
            let file = file.map_err(|error| error.to_string())?;
            let name = file.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || retained.contains(name) {
                continue;
            }
            let _ = fs::remove_file(file.path());
        }
        Ok(())
    }
}

fn capture_id(capture: &Capture) -> String {
    let mut hasher = blake3::Hasher::new();
    for item in &capture.items {
        hasher.update(&(item.representations.len() as u64).to_le_bytes());
        for representation in &item.representations {
            hasher.update(&(representation.type_name.len() as u64).to_le_bytes());
            hasher.update(representation.type_name.as_bytes());
            hasher.update(&(representation.data.len() as u64).to_le_bytes());
            hasher.update(&representation.data);
        }
    }
    hasher.finalize().to_hex().to_string()
}

fn is_image_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "public.png" | "public.tiff" | "public.jpeg" | "com.compuserve.gif"
    ) || type_name.starts_with("public.heic")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CapturedItem, CapturedRepresentation, now_millis};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn storage() -> Storage {
        static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "pasteboard-test-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
        Storage::at(root).unwrap()
    }

    fn capture(text: &str) -> Capture {
        Capture {
            items: vec![CapturedItem {
                representations: vec![CapturedRepresentation {
                    type_name: "public.utf8-plain-text".into(),
                    data: text.as_bytes().to_vec(),
                }],
            }],
            title: text.into(),
            kind: EntryKind::Text,
            source_name: None,
            source_bundle: None,
            created_at: now_millis(),
            total_size: text.len(),
        }
    }

    #[test]
    fn saves_and_restores_representations() {
        let storage = storage();
        let PrepareResult::New(entry) = storage.prepare(capture("hello"), &[]).unwrap() else {
            panic!("expected new entry");
        };
        storage
            .persist(std::slice::from_ref(entry.as_ref()))
            .unwrap();
        let loaded = storage.load();
        assert_eq!(loaded.len(), 1);
        let representation = &loaded[0].items[0].representations[0];
        assert_eq!(storage.read(&representation.object).unwrap(), b"hello");
        fs::remove_dir_all(storage.root).unwrap();
    }

    #[test]
    fn reads_only_the_requested_prefix() {
        let storage = storage();
        let PrepareResult::New(entry) = storage
            .prepare(capture("prefix-only-content"), &[])
            .unwrap()
        else {
            panic!("expected new entry");
        };
        let representation = &entry.items[0].representations[0];
        assert_eq!(
            storage.read_prefix(&representation.object, 6).unwrap(),
            b"prefix"
        );
        fs::remove_dir_all(storage.root).unwrap();
    }

    #[test]
    fn duplicate_does_not_write_an_entry() {
        let storage = storage();
        let capture = capture("same");
        let id = capture_id(&capture);
        assert!(matches!(
            storage.prepare(capture, &[id]).unwrap(),
            PrepareResult::Duplicate(_)
        ));
        fs::remove_dir_all(storage.root).unwrap();
    }

    #[test]
    fn garbage_collection_only_removes_unreferenced_objects() {
        let storage = storage();
        let PrepareResult::New(entry) = storage.prepare(capture("retained"), &[]).unwrap() else {
            panic!("expected new entry");
        };
        let orphan = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bin";
        storage.write_object(orphan, b"orphan").unwrap();
        storage
            .persist(std::slice::from_ref(entry.as_ref()))
            .unwrap();
        assert!(!storage.objects.join(orphan).exists());
        assert!(
            storage
                .objects
                .join(&entry.items[0].representations[0].object)
                .exists()
        );
        fs::remove_dir_all(storage.root).unwrap();
    }
}
