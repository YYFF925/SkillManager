//! 库内维护操作：分类移动与重命名、标签增删与全库治理、管理资料保存。
//!
//! 所有操作只改库内文件（SkillManagerVault 是共享内容真值），不写本机状态、不部署。

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::domain::{Domain, SkillRef, names_equal, validate_category_name};
use crate::error::{CoreError, Result};
use crate::manager::{MetaFile, SupportDecl};
use crate::vault::index::SkillIndex;
use crate::vault::scan;

/// 批量操作的单项结果。
#[derive(Clone, Debug, Serialize)]
pub struct ManageItem {
    pub skill: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl ManageItem {
    fn ok(reference: &SkillRef) -> Self {
        Self {
            skill: reference.to_string(),
            ok: true,
            message: None,
        }
    }

    fn failed(reference: &SkillRef, error: CoreError) -> Self {
        Self {
            skill: reference.to_string(),
            ok: false,
            message: Some(error.to_string()),
        }
    }
}

fn not_found(reference: &SkillRef) -> CoreError {
    CoreError::SkillNotFound {
        domain: reference.domain.to_string(),
        name: reference.name.clone(),
    }
}

/// 定位技能目录。索引从库文件重建，因此外部移动目录后仍能解析。
pub fn locate(root: &Path, reference: &SkillRef) -> Result<PathBuf> {
    let index = SkillIndex::build(root)?;
    index
        .get(reference)
        .map(|entry| entry.dir.clone())
        .ok_or_else(|| not_found(reference))
}

/// 同域及共享域同名校验（大小写不敏感）；`ignore` 用于忽略技能自身（原地改写/升级）。
///
/// 规则：
/// - `Code` 与 `Lobster` 允许同名各自独立存在；
/// - `Shared` 不能与 `Code`、`Lobster` 或 `Shared` 中已有技能重名；
/// - 往 `Code` 或 `Lobster` 写入时，也不能与 `Shared` 中已有技能重名。
pub fn ensure_unique_name(
    root: &Path,
    domain: Domain,
    name: &str,
    ignore: Option<&Path>,
) -> Result<()> {
    let check_domains: &[Domain] = match domain {
        Domain::Code => &[Domain::Code, Domain::Shared],
        Domain::Lobster => &[Domain::Lobster, Domain::Shared],
        Domain::Shared => &[Domain::Code, Domain::Lobster, Domain::Shared],
    };
    for &check_domain in check_domains {
        for scanned in scan::scan_domain(root, check_domain)? {
            if !names_equal(&scanned.name, name) {
                continue;
            }
            if let Some(ignore) = ignore {
                if same_path(&scanned.dir, ignore) {
                    continue;
                }
            }
            return Err(CoreError::DuplicateSkill {
                domain: check_domain.to_string(),
                name: name.to_string(),
            });
        }
    }
    Ok(())
}

/// 分类移动：移动实际目录，技能名与身份不变（FR-003）。
pub fn move_to_category(
    root: &Path,
    reference: &SkillRef,
    category: Option<&str>,
) -> Result<PathBuf> {
    if let Some(category) = category {
        validate_category_name(category)?;
    }

    let source = locate(root, reference)?;
    let target = reference.dir_in(root, category);
    if same_path(&source, &target) {
        return Ok(target);
    }

    // 目标目录已被占用（含大小写不同的同名技能）时阻止，并给出可定位原因。
    if target.exists() {
        return Err(blocked_move(reference, &target));
    }
    let index = SkillIndex::build(root)?;
    if let Some(other) = index.all().iter().find(|entry| {
        entry.domain == reference.domain
            && names_equal(&entry.name, &reference.name)
            && entry.category.as_deref() == category
            && !same_path(&entry.dir, &source)
    }) {
        return Err(blocked_move(reference, &other.dir));
    }

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| CoreError::io(parent, err))?;
    }
    std::fs::rename(&source, &target).map_err(|err| CoreError::io(target.clone(), err))?;
    Ok(target)
}

/// 重命名一级分类目录：该分类下全部技能一并移动，技能名与部署名不变（FR-003）。
///
/// 在编码库或龙虾库执行时，会一并处理 `shared/` 中的同名分类目录；目标分类已存在时拒绝合并；同名不改动。
pub fn rename_category(root: &Path, domain: Domain, from: &str, to: &str) -> Result<usize> {
    let from = from.trim();
    let to = to.trim();
    validate_category_name(from)?;
    validate_category_name(to)?;
    if from == to {
        return Ok(0);
    }

    let candidate_domains: &[Domain] = match domain {
        Domain::Shared => &[Domain::Shared],
        Domain::Code => &[Domain::Code, Domain::Shared],
        Domain::Lobster => &[Domain::Lobster, Domain::Shared],
    };

    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    for &d in candidate_domains {
        let source = root.join(d.dir_name()).join(from);
        if source.is_dir() {
            let target = root.join(d.dir_name()).join(to);
            pairs.push((source, target));
        }
    }

    if pairs.is_empty() {
        return Err(CoreError::other(format!(
            "分类「{from}」不存在（{}）",
            domain.label()
        )));
    }
    for (source, target) in &pairs {
        if target.exists() && !same_path(source, target) {
            return Err(CoreError::other(format!(
                "目标分类「{to}」已存在，未重命名"
            )));
        }
    }

    for (source, target) in &pairs {
        std::fs::rename(source, target).map_err(|err| CoreError::io(target.clone(), err))?;
    }

    let index = SkillIndex::build(root)?;
    Ok(index
        .all()
        .iter()
        .filter(|entry| {
            entry.domain.visible_in(domain)
                && entry
                    .category
                    .as_deref()
                    .is_some_and(|category| names_equal(category, to))
        })
        .count())
}

fn blocked_move(reference: &SkillRef, target: &Path) -> CoreError {
    CoreError::other(format!(
        "目标分类目录已存在，未移动：{}（技能 {reference}）",
        target.display()
    ))
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 管理资料写入
// ---------------------------------------------------------------------------

/// 管理资料修改请求；`None` 表示保持原值（不是清空）。
#[derive(Clone, Debug, Default)]
pub struct MetaUpdate {
    /// `Some(None)` = 清除注释。
    pub comment: Option<Option<String>>,
    /// `Some(vec)` = 替换标签集合。
    pub tags: Option<Vec<String>>,
    /// `Some(All)` = 删除限制键恢复“全部”。
    pub agents: Option<SupportDecl>,
    pub oses: Option<SupportDecl>,
}

/// 一次加载、就地改键、写回：不传的字段保持原值，未知字段保留。
pub fn update_meta(root: &Path, reference: &SkillRef, update: &MetaUpdate) -> Result<()> {
    let dir = locate(root, reference)?;
    let mut meta = MetaFile::load(&dir)?;
    if let Some(tags) = &update.tags {
        meta.set_tags(tags);
    }
    if let Some(comment) = &update.comment {
        meta.set_comment(comment.as_deref());
    }
    if let Some(agents) = &update.agents {
        meta.set_agents(agents);
    }
    if let Some(oses) = &update.oses {
        meta.set_oses(oses);
    }
    meta.save(&dir)
}

/// 替换标签集合（空集合=无标签）。
pub fn set_tags(root: &Path, reference: &SkillRef, tags: &[String]) -> Result<()> {
    update_meta(
        root,
        reference,
        &MetaUpdate {
            tags: Some(tags.to_vec()),
            ..MetaUpdate::default()
        },
    )
}

/// 设置或清除中文注释。
pub fn set_comment(root: &Path, reference: &SkillRef, comment: Option<&str>) -> Result<()> {
    update_meta(
        root,
        reference,
        &MetaUpdate {
            comment: Some(comment.map(str::to_string)),
            ..MetaUpdate::default()
        },
    )
}

/// 设置支持声明；`All` 删除对应键恢复“全部”。
pub fn set_support(
    root: &Path,
    reference: &SkillRef,
    agents: SupportDecl,
    oses: SupportDecl,
) -> Result<()> {
    update_meta(
        root,
        reference,
        &MetaUpdate {
            agents: Some(agents),
            oses: Some(oses),
            ..MetaUpdate::default()
        },
    )
}

// ---------------------------------------------------------------------------
// 批量标签增删
// ---------------------------------------------------------------------------

/// 批量添加标签；只增减目标标签，其他标签原样保留。
pub fn add_tags_many(root: &Path, references: &[SkillRef], tags: &[String]) -> Vec<ManageItem> {
    apply_tags(root, references, tags, true)
}

/// 批量移除标签；只增减目标标签，其他标签原样保留。
pub fn detach_tags_many(root: &Path, references: &[SkillRef], tags: &[String]) -> Vec<ManageItem> {
    apply_tags(root, references, tags, false)
}

fn apply_tags(
    root: &Path,
    references: &[SkillRef],
    tags: &[String],
    add: bool,
) -> Vec<ManageItem> {
    references
        .iter()
        .map(|reference| match update_tags(root, reference, tags, add) {
            Ok(()) => ManageItem::ok(reference),
            Err(err) => ManageItem::failed(reference, err),
        })
        .collect()
}

fn update_tags(root: &Path, reference: &SkillRef, tags: &[String], add: bool) -> Result<()> {
    let dir = locate(root, reference)?;
    let mut meta = MetaFile::load(&dir)?;
    let mut current = meta.meta()?.tags;

    for tag in tags {
        let tag = tag.trim();
        if tag.is_empty() {
            continue;
        }
        if add {
            current.push(tag.to_string());
        } else {
            current.retain(|existing| existing != tag);
        }
    }

    meta.set_tags(&current);
    meta.save(&dir)
}

// ---------------------------------------------------------------------------
// 全库标签治理
// ---------------------------------------------------------------------------

/// 全库重命名标签（两域都生效）；返回受影响技能数。
pub fn rename_tag(root: &Path, old: &str, new: &str) -> Result<usize> {
    let old = old.trim();
    let new = new.trim();
    if old.is_empty() || new.is_empty() {
        return Err(CoreError::other("标签名不能为空"));
    }
    if old == new {
        return Ok(0);
    }

    let index = SkillIndex::build(root)?;
    let mut affected = 0;
    for entry in index.all() {
        if !entry.tags.iter().any(|tag| tag == old) {
            continue;
        }
        let mut meta = MetaFile::load(&entry.dir)?;
        let tags: Vec<String> = meta
            .meta()?
            .tags
            .into_iter()
            .map(|tag| if tag == old { new.to_string() } else { tag })
            .collect();
        meta.set_tags(&tags);
        meta.save(&entry.dir)?;
        affected += 1;
    }
    Ok(affected)
}

/// 全库删除标签关联（两域都生效，不删除技能）；返回受影响技能数。
pub fn remove_tag(root: &Path, tag: &str) -> Result<usize> {
    let tag = tag.trim();
    if tag.is_empty() {
        return Err(CoreError::other("标签名不能为空"));
    }

    let index = SkillIndex::build(root)?;
    let mut affected = 0;
    for entry in index.all() {
        if !entry.tags.iter().any(|existing| existing == tag) {
            continue;
        }
        let mut meta = MetaFile::load(&entry.dir)?;
        let tags: Vec<String> = meta
            .meta()?
            .tags
            .into_iter()
            .filter(|existing| existing != tag)
            .collect();
        meta.set_tags(&tags);
        meta.save(&entry.dir)?;
        affected += 1;
    }
    Ok(affected)
}

// ---------------------------------------------------------------------------
// 库内技能文件直接写入与删除（供内置管理 Agent 与显式 CLI 维护）
// ---------------------------------------------------------------------------

/// 校验并规范化技能目录内相对路径；拒绝路径穿越及 `.manager/` / `.git/`。
pub fn validate_skill_rel_path(rel: &str) -> Result<PathBuf> {
    let trimmed = rel.trim();
    if trimmed.is_empty() {
        return Err(CoreError::other("技能内文件路径不能为空"));
    }
    let normalized = trimmed.replace('\\', "/");
    if normalized.starts_with('/') || normalized.starts_with('~') || normalized.ends_with('/') {
        return Err(CoreError::other(format!(
            "技能内文件路径不合法：{rel}"
        )));
    }
    if normalized.contains("//") {
        return Err(CoreError::other(format!(
            "技能内文件路径不能包含空路径段：{rel}"
        )));
    }

    let mut out = PathBuf::new();
    let mut parts = Vec::new();
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(CoreError::other(format!(
                "技能内文件路径不合法：{rel}"
            )));
        }
        parts.push(segment);
    }

    // 拦截 Windows 盘符等系统前缀（如 C:foo）。
    if let Some(first_comp) = Path::new(&normalized).components().next() {
        if matches!(
            first_comp,
            std::path::Component::Prefix(_) | std::path::Component::RootDir
        ) {
            return Err(CoreError::other(format!(
                "技能内文件路径不能是绝对路径：{rel}"
            )));
        }
    }

    if let Some(first) = parts.first() {
        if first.eq_ignore_ascii_case(".manager") || first.eq_ignore_ascii_case(".git") {
            return Err(CoreError::other(
                "不能直接修改 .manager/ 或 .git/ 目录；请使用 skill set / translation / overlay 等专用管理命令",
            ));
        }
    }

    for part in parts {
        out.push(part);
    }
    Ok(out)
}

fn ensure_within_skill_dir(base: &Path, rel: &Path, rel_raw: &str) -> Result<()> {
    let comps: Vec<_> = rel.components().collect();
    let mut probe = base.to_path_buf();
    for (idx, comp) in comps.iter().enumerate() {
        probe.push(comp);
        match std::fs::symlink_metadata(&probe) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let resolved = probe.canonicalize().map_err(|_| {
                        CoreError::other(format!("文件路径包含无效符号链接：{rel_raw}"))
                    })?;
                    if !resolved.starts_with(base) {
                        return Err(CoreError::other(format!(
                            "文件路径越出技能目录边界：{rel_raw}"
                        )));
                    }
                } else {
                    let resolved = probe
                        .canonicalize()
                        .map_err(|err| CoreError::io(probe.clone(), err))?;
                    if !resolved.starts_with(base) {
                        return Err(CoreError::other(format!(
                            "文件路径越出技能目录边界：{rel_raw}"
                        )));
                    }
                }
                if idx + 1 == comps.len() && meta.is_dir() {
                    return Err(CoreError::other(format!(
                        "目标路径是目录，不能按文件操作：{rel_raw}"
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err) => return Err(CoreError::io(probe, err)),
        }
    }
    Ok(())
}

/// 写入或创建技能目录内的普通文件（新建缺失的父目录）；返回完整路径与写入字节数。
pub fn write_skill_file(
    root: &Path,
    reference: &SkillRef,
    rel_path: &str,
    content: &[u8],
) -> Result<(PathBuf, u64)> {
    let dir = locate(root, reference)?;
    let rel = validate_skill_rel_path(rel_path)?;
    let base = dir
        .canonicalize()
        .map_err(|err| CoreError::io(dir.clone(), err))?;
    ensure_within_skill_dir(&base, &rel, rel_path)?;

    let target = base.join(&rel);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| CoreError::io(parent.to_path_buf(), err))?;
    }
    std::fs::write(&target, content).map_err(|err| CoreError::io(target.clone(), err))?;
    Ok((dir.join(&rel), content.len() as u64))
}

/// 删除技能目录内的普通文件（幂等；禁止删除入口文件 `SKILL.md`）。
pub fn remove_skill_file(root: &Path, reference: &SkillRef, rel_path: &str) -> Result<bool> {
    let dir = locate(root, reference)?;
    let rel = validate_skill_rel_path(rel_path)?;
    if rel.components().count() == 1 && rel.to_string_lossy().eq_ignore_ascii_case("SKILL.md") {
        return Err(CoreError::other(
            "不能删除技能入口文件 SKILL.md；如需删除整个技能请使用 skill delete",
        ));
    }

    let base = dir
        .canonicalize()
        .map_err(|err| CoreError::io(dir.clone(), err))?;
    ensure_within_skill_dir(&base, &rel, rel_path)?;

    let target = base.join(&rel);
    match std::fs::symlink_metadata(&target) {
        Ok(meta) => {
            if meta.is_dir() {
                return Err(CoreError::other(format!(
                    "不能按文件删除目录：{rel_path}"
                )));
            }
            std::fs::remove_file(&target).map_err(|err| CoreError::io(target, err))?;
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(CoreError::io(target, err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_and_unique_name_share_case_insensitive_comparison() {
        let root = tempfile::TempDir::new().unwrap();
        let dir = root.path().join("code/alpha");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "a").unwrap();

        assert!(ensure_unique_name(root.path(), Domain::Code, "ALPHA", None).is_err());
        assert!(ensure_unique_name(root.path(), Domain::Code, "alpha", Some(&dir)).is_ok());
        assert!(ensure_unique_name(root.path(), Domain::Lobster, "alpha", None).is_ok());
    }

    #[test]
    fn write_and_remove_skill_files_enforce_boundaries() {
        let root = tempfile::TempDir::new().unwrap();
        let dir = root.path().join("code/alpha");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "# Old\n").unwrap();
        let reference = SkillRef::new(Domain::Code, "alpha").unwrap();

        // 改写 SKILL.md 与新增嵌套文件
        let (_, size) = write_skill_file(root.path(), &reference, "SKILL.md", b"# New\n").unwrap();
        assert_eq!(size, 6);
        assert_eq!(std::fs::read_to_string(dir.join("SKILL.md")).unwrap(), "# New\n");

        write_skill_file(
            root.path(),
            &reference,
            "references/guide.md",
            b"guide body\n",
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("references/guide.md")).unwrap(),
            "guide body\n"
        );

        // 删除辅助文件 & 幂等
        assert!(remove_skill_file(root.path(), &reference, "references/guide.md").unwrap());
        assert!(!dir.join("references/guide.md").exists());
        assert!(!remove_skill_file(root.path(), &reference, "references/guide.md").unwrap());

        // 拦截越界、.manager/.git 与删除 SKILL.md
        assert!(write_skill_file(root.path(), &reference, "../escape.md", b"x").is_err());
        assert!(write_skill_file(root.path(), &reference, ".manager/meta.yaml", b"x").is_err());
        assert!(write_skill_file(root.path(), &reference, ".git/config", b"x").is_err());
        assert!(remove_skill_file(root.path(), &reference, "SKILL.md").is_err());
        assert!(remove_skill_file(root.path(), &reference, "skill.md").is_err());
    }
}
