use serde::Serialize;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};
static SEQ: AtomicU64 = AtomicU64::new(1);

pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let name = path
        .file_name()
        .ok_or("invalid JSON path")?
        .to_string_lossy();
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    let result = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    result.and_then(|_| fs::rename(&tmp, path)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("aria-atomic-{}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("test.json");
        write_json_atomic(&path, &1).unwrap();
        write_json_atomic(&path, &"中文").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), r#""中文""#);
        assert!(write_json_atomic(&dir.join("blocked"), &1).is_ok());
        assert!(write_json_atomic(&dir.join("blocked/file"), &1).is_err());
        fs::create_dir(dir.join("target")).unwrap();
        assert!(write_json_atomic(&dir.join("target"), &1).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(dir).unwrap();
    }
}
