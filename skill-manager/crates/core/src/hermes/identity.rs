//! Hermes 档案人格源（已撤回对 `SOUL.md` 的写入）。
//!
//! 2026-12-02：Hermes 界面大优化后，各档案 `SOUL.md` 改由 Hermes 自身管理。
//! Skill Manager 不再提供人格源编辑，也不再覆盖本机 `SOUL.md`。
//! 库内若仍有遗留 `hermes-identity/`，只当普通库文件随 Git 同步，不是人格真值。

use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::{CoreError, Result};
use crate::vault::compose_instructions;

/// 人格源目录（相对 SkillManagerVault 根）。遗留目录，不再作为产品真值。
pub const IDENTITY_DIR: &str = "hermes-identity";
/// 全局人格源文件名。
pub const GLOBAL_FILE: &str = "global.md";
/// 合成字符数接近 Hermes 截断地板时提示（官方默认下限约 2 万字符）。
pub const LONG_SOUL_CHARS: usize = 20_000;
/// 2026-12-02 用户裁决：SOUL 改由 Hermes 管理，Skill Manager 不再写入。
pub const IDENTITY_WITHDRAWN: &str =
    "Hermes 档案的 SOUL 已改由 Hermes 自身管理，Skill Manager 不再编辑或覆盖各档案 SOUL.md";

/// 一次编辑/读取的作用域。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdentityScope {
    Global,
    Profile(String),
}

impl IdentityScope {
    /// 解析 `global` 或档案 id。
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CoreError::other("人格作用域不能为空（global 或档案 id）"));
        }
        if trimmed == "global" {
            Ok(IdentityScope::Global)
        } else {
            Ok(IdentityScope::Profile(trimmed.to_string()))
        }
    }

    /// 对外的作用域字符串。
    pub fn as_str(&self) -> &str {
        match self {
            IdentityScope::Global => "global",
            IdentityScope::Profile(id) => id,
        }
    }

    /// 源文件名。
    pub fn file_name(&self) -> String {
        match self {
            IdentityScope::Global => GLOBAL_FILE.to_string(),
            IdentityScope::Profile(id) => format!("{id}.md"),
        }
    }
}

/// 四态拼接：去空白；双空→空；单侧有→只用该侧；双有→专属\\n\\n全局（全局拼接到最后）。
pub fn compose_identity(global: &str, profile: &str) -> String {
    compose_instructions(profile, global)
}

/// 一个档案的分发结果。
#[derive(Clone, Debug, Serialize)]
pub struct IdentityTargetResult {
    pub profile: String,
    pub path: String,
    pub ok: bool,
    pub chars: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 一次源读取结果。
#[derive(Clone, Debug, Serialize)]
pub struct IdentitySourceView {
    pub scope: String,
    /// 该作用域的源内容；文件不存在按空内容。
    pub source: String,
    /// 按拼接规则得到的合成预览。
    pub composed: String,
}

/// 人格源服务。写入与分发已撤回；读取仅用于遗留库文件。
pub struct IdentityService {
    vault_root: PathBuf,
    #[allow(dead_code)]
    hermes_root: PathBuf,
}

impl IdentityService {
    pub fn new(vault_root: PathBuf, home: PathBuf) -> Self {
        Self::with_hermes_root(vault_root, super::hermes_home(&home))
    }

    pub fn with_hermes_root(vault_root: PathBuf, hermes_root: PathBuf) -> Self {
        Self {
            vault_root,
            hermes_root,
        }
    }

    /// 人格源目录。
    pub fn sources_dir(&self) -> PathBuf {
        self.vault_root.join(IDENTITY_DIR)
    }

    fn source_path(&self, scope: &IdentityScope) -> PathBuf {
        self.sources_dir().join(scope.file_name())
    }

    /// 读取源内容：文件不存在返回空串；其它读取失败如实报错。
    pub fn read_source(&self, scope: &IdentityScope) -> Result<String> {
        read_source_file(&self.source_path(scope))
    }

    /// 读取作用域源内容与合成预览。
    pub fn get(&self, scope: &IdentityScope) -> Result<IdentitySourceView> {
        let source = self.read_source(scope)?;
        let composed = match scope {
            IdentityScope::Global => source.trim().to_string(),
            IdentityScope::Profile(_) => {
                let global = self.read_source(&IdentityScope::Global)?;
                compose_identity(&global, &source)
            }
        };
        Ok(IdentitySourceView {
            scope: scope.as_str().to_string(),
            source,
            composed,
        })
    }

    /// 已撤回：不再写入库内人格源，也不覆盖本机 `SOUL.md`。
    pub fn save(
        &self,
        _scope: &IdentityScope,
        _content: &str,
    ) -> Result<Vec<IdentityTargetResult>> {
        Err(CoreError::other(IDENTITY_WITHDRAWN))
    }

    /// 已撤回：不再按库内源覆盖本机 `SOUL.md`。
    pub fn distribute(&self) -> Result<Vec<IdentityTargetResult>> {
        Err(CoreError::other(IDENTITY_WITHDRAWN))
    }

    /// 某档案的合成内容（专属 + 全局）。
    pub fn compose_for(&self, profile_id: &str) -> Result<String> {
        let global = self.read_source(&IdentityScope::Global)?;
        let exclusive = self.read_source(&IdentityScope::Profile(profile_id.to_string()))?;
        Ok(compose_identity(&global, &exclusive))
    }

    /// 人格源整体签名（用于判断库拉取后源是否变化）。
    pub fn signature(&self) -> Result<String> {
        source_signature(&self.sources_dir())
    }
}

fn read_source_file(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(CoreError::io(path.to_path_buf(), err)),
    }
}

fn source_signature(dir: &Path) -> Result<String> {
    let mut entries: Vec<(String, String)> = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(iter) => {
            for entry in iter {
                let entry = entry.map_err(|err| CoreError::io(dir.to_path_buf(), err))?;
                let file_name = entry.file_name().to_string_lossy().into_owned();
                if !file_name.ends_with(".md") {
                    continue;
                }
                let content = read_source_file(&entry.path())?;
                entries.push((file_name, content));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(CoreError::io(dir.to_path_buf(), err)),
    }
    entries.sort();
    let mut hasher = Sha256::new();
    for (name, content) in entries {
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        hasher.update(content.as_bytes());
        hasher.update([0u8]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermes::profiles::{DEFAULT_PROFILE, PROFILE_IDENTITY_MARKERS};

    fn write_profile(root: &Path, name: &str) {
        let home = if name == DEFAULT_PROFILE {
            root.to_path_buf()
        } else {
            root.join("profiles").join(name)
        };
        std::fs::create_dir_all(home.join("skills")).unwrap();
        std::fs::write(
            home.join(PROFILE_IDENTITY_MARKERS[0]),
            "skills:\n  disabled:\n",
        )
        .unwrap();
    }

    #[test]
    fn compose_covers_four_states() {
        assert_eq!(compose_identity("", ""), "");
        assert_eq!(compose_identity("  全局  ", ""), "全局");
        assert_eq!(compose_identity("", "专属"), "专属");
        assert_eq!(compose_identity("全局", "专属"), "专属\n\n全局");
    }

    #[test]
    fn source_scope_file_names() {
        assert_eq!(
            IdentityScope::parse("global").unwrap().file_name(),
            "global.md"
        );
        assert_eq!(
            IdentityScope::parse("drawing").unwrap().file_name(),
            "drawing.md"
        );
        assert_eq!(
            IdentityScope::parse("default").unwrap().file_name(),
            "default.md"
        );
        assert!(IdentityScope::parse("  ").is_err());
    }

    #[test]
    fn missing_source_is_empty_but_read_failure_is_reported() {
        let root = tempfile::TempDir::new().unwrap();
        let dir = root.path().join(IDENTITY_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_source_file(&dir.join(GLOBAL_FILE)).unwrap(), "");
        std::fs::create_dir_all(dir.join(GLOBAL_FILE)).unwrap();
        assert!(read_source_file(&dir.join(GLOBAL_FILE)).is_err());
    }

    #[test]
    fn save_and_distribute_are_withdrawn_and_leave_soul_untouched() {
        let vault = tempfile::TempDir::new().unwrap();
        let home = tempfile::TempDir::new().unwrap();
        let hermes = home.path().join(".hermes");
        write_profile(&hermes, DEFAULT_PROFILE);
        write_profile(&hermes, "blank");
        std::fs::write(hermes.join("SOUL.md"), "旧 default 人格").unwrap();
        std::fs::write(hermes.join("profiles/blank/SOUL.md"), "旧 blank 人格").unwrap();

        let service = IdentityService::with_hermes_root(
            vault.path().to_path_buf(),
            home.path().join(".hermes"),
        );
        let save_err = service
            .save(&IdentityScope::Global, "全局人格")
            .expect_err("save 已撤回");
        assert!(
            save_err.to_string().contains("Hermes 自身管理"),
            "{save_err}"
        );
        let dist_err = service.distribute().expect_err("distribute 已撤回");
        assert!(
            dist_err.to_string().contains("Hermes 自身管理"),
            "{dist_err}"
        );
        assert_eq!(
            std::fs::read_to_string(hermes.join("SOUL.md")).unwrap(),
            "旧 default 人格"
        );
        assert_eq!(
            std::fs::read_to_string(hermes.join("profiles/blank/SOUL.md")).unwrap(),
            "旧 blank 人格"
        );
        assert!(!vault.path().join(IDENTITY_DIR).exists());
    }

    #[test]
    fn signature_changes_when_source_changes() {
        let vault = tempfile::TempDir::new().unwrap();
        let home = tempfile::TempDir::new().unwrap();
        let service = IdentityService::with_hermes_root(
            vault.path().to_path_buf(),
            home.path().join(".hermes"),
        );
        let empty = service.signature().unwrap();
        let dir = service.sources_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(GLOBAL_FILE), "hello").unwrap();
        let filled = service.signature().unwrap();
        assert_ne!(empty, filled);
    }
}
