//! Hermes curator lock：写在该档案 `skills/.usage.json` 里对应技能名的 `locked: true`。
//!
//! 与 `hermes curator lock` 同一份记录。锁定挡的是 Hermes Agent 改写，不挡 SkillManager。
//! 刷新副本时不得冲掉这份文件里其它字段。

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::error::{CoreError, Result};

const USAGE_FILE: &str = ".usage.json";

/// 该档案 `skills/.usage.json` 路径。
pub fn usage_path(skills_dir: &Path) -> std::path::PathBuf {
    skills_dir.join(USAGE_FILE)
}

/// 读取该档案是否已锁定某技能（文件缺失或无法解析视为未锁定）。
pub fn is_locked(skills_dir: &Path, name: &str) -> bool {
    match load_usage(skills_dir) {
        Ok(map) => map
            .get(name)
            .and_then(Value::as_object)
            .and_then(|obj| obj.get("locked"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        Err(_) => false,
    }
}

/// 将某技能标为锁定；保留该技能及其它技能已有字段。
pub fn lock_skill(skills_dir: &Path, name: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err(CoreError::other("锁定技能名不能为空"));
    }
    std::fs::create_dir_all(skills_dir)
        .map_err(|err| CoreError::io(skills_dir.to_path_buf(), err))?;
    let path = usage_path(skills_dir);
    let mut map = load_usage(skills_dir)?;
    let entry = map
        .entry(name.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    match entry {
        Value::Object(obj) => {
            obj.insert("locked".into(), Value::Bool(true));
        }
        other => {
            let mut obj = Map::new();
            obj.insert("locked".into(), Value::Bool(true));
            *other = Value::Object(obj);
        }
    }
    let body = serde_json::to_string_pretty(&map)
        .map_err(|err| CoreError::other(format!("序列化 Hermes 锁定记录失败：{err}")))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format!("{body}\n")).map_err(|err| CoreError::io(tmp.clone(), err))?;
    std::fs::rename(&tmp, &path).map_err(|err| CoreError::io(path, err))?;
    Ok(())
}

fn load_usage(skills_dir: &Path) -> Result<BTreeMap<String, Value>> {
    let path = usage_path(skills_dir);
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let text = std::fs::read_to_string(&path).map_err(|err| CoreError::io(path.clone(), err))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(BTreeMap::new());
    }
    match serde_json::from_str::<BTreeMap<String, Value>>(trimmed) {
        Ok(map) => Ok(map),
        Err(err) => Err(CoreError::other(format!(
            "读取 Hermes 锁定记录失败（{}）：{err}",
            path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_merges_without_dropping_other_fields() {
        let dir = tempfile::TempDir::new().unwrap();
        let skills = dir.path().join("skills");
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(
            skills.join(".usage.json"),
            r#"{"alpha":{"pinned":true,"use_count":3},"beta":{"locked":false}}"#,
        )
        .unwrap();
        lock_skill(&skills, "alpha").unwrap();
        lock_skill(&skills, "gamma").unwrap();
        assert!(is_locked(&skills, "alpha"));
        assert!(!is_locked(&skills, "beta"));
        assert!(is_locked(&skills, "gamma"));
        let text = std::fs::read_to_string(skills.join(".usage.json")).unwrap();
        let map: BTreeMap<String, Value> = serde_json::from_str(&text).unwrap();
        assert_eq!(map["alpha"]["pinned"], true);
        assert_eq!(map["alpha"]["use_count"], 3);
        assert_eq!(map["alpha"]["locked"], true);
    }
}
