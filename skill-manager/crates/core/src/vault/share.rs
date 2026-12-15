//! 升级为共享技能（`skill share`）：将单域技能迁移至 `shared/` 底层目录。
//!
//! 升级保留分类与 `.manager/` 管理资料，不允许与任一库已有技能重名（大小写不敏感），
//! 并原子迁移本机 SQLite 中的部署记录、Hermes 档案启用名单与上游检查状态。

use std::path::Path;

use crate::domain::{Domain, SkillRef};
use crate::error::{CoreError, Result};
use crate::state::StateStore;
use crate::vault::index::SkillIndex;
use crate::vault::manage::ensure_unique_name;

/// 将非共享技能（`code/<name>` 或 `lobster/<name>`）升级为共享技能（`shared/<name>`）。
pub fn promote_to_shared(
    vault_root: &Path,
    state: &StateStore,
    reference: &SkillRef,
) -> Result<SkillRef> {
    if reference.domain == Domain::Shared {
        return Err(CoreError::other(format!("该技能已经是共享技能：{reference}")));
    }

    let index = SkillIndex::build(vault_root)?;
    let entry = index.get(reference).ok_or_else(|| CoreError::SkillNotFound {
        domain: reference.domain.to_string(),
        name: reference.name.clone(),
    })?;

    ensure_unique_name(vault_root, Domain::Shared, &entry.name, Some(&entry.dir))?;

    let target_ref = SkillRef {
        domain: Domain::Shared,
        name: entry.name.clone(),
    };
    let target = target_ref.dir_in(vault_root, entry.category.as_deref());
    if target.exists() {
        return Err(CoreError::DuplicateSkill {
            domain: Domain::Shared.to_string(),
            name: entry.name.clone(),
        });
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| CoreError::io(parent, err))?;
    }
    std::fs::rename(&entry.dir, &target).map_err(|err| CoreError::io(target.clone(), err))?;

    state.migrate_skill_domain(reference.domain, Domain::Shared, &entry.name)?;
    Ok(target_ref)
}
