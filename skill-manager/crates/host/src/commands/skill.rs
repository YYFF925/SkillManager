//! 技能库管理命令：薄封装 core，不承载业务规则。
//!
//! JSON 字段与 CLI 的同名操作保持一致，前端只调用这里。

use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use skill_manager_core::AppContext;
use skill_manager_core::deploy::{DeployItemView, DeploymentService};
use skill_manager_core::domain::{Domain, SkillRef, names_equal};
use skill_manager_core::error::CoreError;
use skill_manager_core::manager::{
    SupportDecl, list_overlays, read_overlay, read_translation, remove_overlay, remove_translation,
    write_overlay, write_translation,
};
use skill_manager_core::output::ItemError;
use skill_manager_core::vault::index::{
    AgentSupport, CategoryFilter, DeploymentView, ReadLang, SearchQuery, SkillBody, SkillDetail,
    SkillIndex, SkillSummary,
};
use skill_manager_core::vault::{self, ArchivedSkill, ManageItem, manage};

use crate::HostRuntime;

// ---------------------------------------------------------------------------
// 参数与视图类型
// ---------------------------------------------------------------------------

/// 支持声明参数：与 CLI 的 `all` / `none` / 名单对应。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportArg {
    /// 删除限制键，恢复该域内全支持。
    All,
    /// 显式空集合（不支持任何目标）。
    Empty,
    /// 明确名单。
    List(Vec<String>),
}

impl SupportArg {
    fn to_decl(&self) -> SupportDecl {
        match self {
            SupportArg::All => SupportDecl::All,
            SupportArg::Empty => SupportDecl::Empty,
            SupportArg::List(list) => SupportDecl::List(list.clone()),
        }
    }
}

/// 阅读语言。
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LangArg {
    Zh,
    Orig,
}

impl From<LangArg> for ReadLang {
    fn from(value: LangArg) -> Self {
        match value {
            LangArg::Zh => ReadLang::Zh,
            LangArg::Orig => ReadLang::Orig,
        }
    }
}

/// 技能列表结果。
#[derive(Clone, Debug, Serialize)]
pub struct SkillListResult {
    pub skills: Vec<SkillSummary>,
    pub total: usize,
    /// 分类联动的标签候选。
    pub tag_candidates: Vec<String>,
    pub categories: Vec<String>,
}

/// 标签重命名结果。
#[derive(Clone, Debug, Serialize)]
pub struct TagRenameResult {
    pub from: String,
    pub to: String,
    pub affected: usize,
}

/// 标签删除结果。
#[derive(Clone, Debug, Serialize)]
pub struct TagRemoveResult {
    pub tag: String,
    pub affected: usize,
}

/// 分类重命名结果。
#[derive(Clone, Debug, Serialize)]
pub struct CategoryRenameResult {
    pub domain: String,
    pub from: String,
    pub to: String,
    pub affected: usize,
}

/// 归档结果。
#[derive(Clone, Debug, Serialize)]
pub struct SkillArchiveView {
    pub archived: Vec<String>,
    pub cleanup: Vec<DeployItemView>,
    pub errors: Vec<ItemError>,
}

/// 从归档还原结果。
#[derive(Clone, Debug, Serialize)]
pub struct SkillRestoreView {
    pub restored: Vec<String>,
    pub errors: Vec<ItemError>,
}

/// 从归档删除结果。
#[derive(Clone, Debug, Serialize)]
pub struct SkillArchiveDeleteView {
    pub deleted: Vec<String>,
    pub errors: Vec<ItemError>,
}

/// 译文状态视图。
#[derive(Clone, Debug, Serialize)]
pub struct TranslationView {
    pub skill: String,
    pub exists: bool,
    pub text: Option<String>,
    pub translation_stale: bool,
}

/// 技能目录内一项文件的阅读结果。
#[derive(Clone, Debug, Serialize)]
pub struct SkillFileView {
    pub skill: String,
    pub path: String,
    /// 非 UTF-8 内容不伪装成文本。
    pub binary: bool,
    pub size: u64,
    pub text: Option<String>,
}

/// 技能目录内一项文件的写入结果。
#[derive(Clone, Debug, Serialize)]
pub struct SkillFileWriteView {
    pub skill: String,
    pub path: String,
    pub size: u64,
    pub written: bool,
}

/// 技能目录内一项文件的删除结果。
#[derive(Clone, Debug, Serialize)]
pub struct SkillFileRemoveView {
    pub skill: String,
    pub path: String,
    pub removed: bool,
}

/// 覆盖层一项。
#[derive(Clone, Debug, Serialize)]
pub struct OverlayEntryView {
    pub agent: Option<String>,
    pub os: Option<String>,
    pub path: String,
    pub size: u64,
}

/// 覆盖层读取结果。
#[derive(Clone, Debug, Serialize)]
pub struct OverlayContentView {
    pub skill: String,
    pub agent: Option<String>,
    pub os: Option<String>,
    pub path: String,
    pub exists: bool,
    /// 非 UTF-8 内容不伪装成文本。
    pub binary: bool,
    pub size: u64,
    pub text: Option<String>,
}

/// 覆盖层写入结果。
#[derive(Clone, Debug, Serialize)]
pub struct OverlayWriteView {
    pub skill: String,
    pub agent: Option<String>,
    pub os: Option<String>,
    pub path: String,
    pub written: bool,
}

/// 覆盖层删除结果。
#[derive(Clone, Debug, Serialize)]
pub struct OverlayRemoveView {
    pub skill: String,
    pub agent: Option<String>,
    pub os: Option<String>,
    pub path: String,
    pub removed: bool,
}

// ---------------------------------------------------------------------------
// 共用
// ---------------------------------------------------------------------------

fn root_of(ctx: &AppContext) -> Result<PathBuf, String> {
    ctx.vault()
        .map(|vault| vault.root().to_path_buf())
        .map_err(|err| err.to_string())
}

fn parse_ref(raw: &str) -> Result<SkillRef, String> {
    SkillRef::parse(raw).map_err(|err| err.to_string())
}

fn parse_refs(raw: &[String]) -> Result<Vec<SkillRef>, String> {
    raw.iter().map(|item| parse_ref(item)).collect()
}

fn with_deploy<T, F>(runtime: &HostRuntime, run: F) -> Result<T, String>
where
    F: FnOnce(&DeploymentService<'_>) -> skill_manager_core::error::Result<T>,
{
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let resolver = ctx.target_resolver().map_err(|err| err.to_string())?;
    let service = DeploymentService::new(root, &resolver, ctx.state());
    run(&service).map_err(|err| err.to_string())
}

fn summary_of(root: &Path, reference: &SkillRef) -> Result<SkillSummary, String> {
    let index = SkillIndex::build(root).map_err(|err| err.to_string())?;
    index
        .get(reference)
        .map(|entry| entry.to_summary())
        .ok_or_else(|| {
            CoreError::SkillNotFound {
                domain: reference.domain.to_string(),
                name: reference.name.clone(),
            }
            .to_string()
        })
}

// ---------------------------------------------------------------------------
// 查询
// ---------------------------------------------------------------------------

/// 组合筛选列出技能。
#[allow(clippy::too_many_arguments)]
pub fn skill_list(
    runtime: &HostRuntime,
    domain: Option<String>,
    query: Option<String>,
    category: Option<String>,
    uncategorized: Option<bool>,
    tags: Option<Vec<String>>,
    agent: Option<String>,
    no_tag: Option<bool>,
    preset: Option<String>,
    deployed_to: Option<String>,
) -> Result<SkillListResult, String> {
    let deployed_target = match &deployed_to {
        Some(raw) => {
            Some(skill_manager_core::deploy::parse_target_arg(raw).map_err(|err| err.to_string())?)
        }
        None => None,
    };

    let domain = match &domain {
        Some(raw) => Some(raw.parse::<Domain>().map_err(|err| err.to_string())?),
        None => None,
    };
    let category = if uncategorized.unwrap_or(false) {
        CategoryFilter::Uncategorized
    } else {
        match &category {
            Some(name) => CategoryFilter::Named(name.clone()),
            None => CategoryFilter::All,
        }
    };

    let root;
    let agent_support;
    let deploy_records;
    {
        let ctx = runtime.get()?;
        root = root_of(&ctx)?;
        agent_support = match &agent {
            Some(key) => {
                let entry = ctx
                    .catalog()
                    .get(key)
                    .ok_or_else(|| format!("{key} 不在内置 Agent 名单中"))?;
                Some(AgentSupport {
                    key: key.clone(),
                    domain: entry.reference_domain,
                })
            }
            None => None,
        };
        deploy_records = if deployed_target.is_some() {
            Some(ctx.state().deployments().map_err(|err| err.to_string())?)
        } else {
            None
        };
    }

    let index = SkillIndex::build(&root).map_err(|err| err.to_string())?;
    let search = SearchQuery {
        domain,
        query,
        category: category.clone(),
        tags: tags.unwrap_or_default(),
        require_untagged: no_tag.unwrap_or(false),
        agent: agent_support,
        preset,
    };
    let mut skills: Vec<SkillSummary> = index
        .search(&search)
        .iter()
        .map(|entry| entry.to_summary_for(domain))
        .collect();
    if let (Some(target), Some(records)) = (&deployed_target, deploy_records.as_ref()) {
        let target = target.as_str();
        skills.retain(|summary| {
            records.iter().any(|record| {
                record.target == target
                    && record.domain.as_str() == summary.domain
                    && names_equal(&record.name, &summary.name)
            })
        });
    }

    Ok(SkillListResult {
        total: skills.len(),
        tag_candidates: index.tag_candidates(domain, &category),
        categories: index.categories(domain),
        skills,
    })
}

/// 技能详情：正文、资料、来源、文件树、库内路径与部署位置。
pub fn skill_get(
    runtime: &HostRuntime,
    reference: String,
) -> Result<SkillDetail, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let index = SkillIndex::build(&root).map_err(|err| err.to_string())?;
    let entry = index.get(&reference).ok_or_else(|| {
        CoreError::SkillNotFound {
            domain: reference.domain.to_string(),
            name: reference.name.clone(),
        }
        .to_string()
    })?;
    let detail = SkillDetail::load(entry, &root).map_err(|err| err.to_string())?;
    let records = ctx
        .state()
        .deployments_for(reference.domain, &reference.name)
        .map_err(|err| err.to_string())?;
    let deployments: Vec<DeploymentView> = records
        .iter()
        .map(|record| DeploymentView {
            target: record.target.clone(),
            target_path: record.target_path.clone(),
            status: record.status.as_str().to_string(),
        })
        .collect();
    let note = if deployments.is_empty() {
        "本机没有部署记录".to_string()
    } else {
        format!("本机部署 {} 项", deployments.len())
    };
    Ok(detail.with_deployments(deployments, note))
}

/// 读取正文；有译文默认中文。
pub fn skill_read(
    runtime: &HostRuntime,
    reference: String,
    lang: Option<LangArg>,
) -> Result<SkillBody, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let index = SkillIndex::build(&root).map_err(|err| err.to_string())?;
    let entry = index.get(&reference).ok_or_else(|| {
        CoreError::SkillNotFound {
            domain: reference.domain.to_string(),
            name: reference.name.clone(),
        }
        .to_string()
    })?;
    skill_manager_core::vault::index::read_body(entry, lang.map(ReadLang::from))
        .map_err(|err| err.to_string())
}

// ---------------------------------------------------------------------------
// 资料写入
// ---------------------------------------------------------------------------

/// 读取技能目录内的一项文件（文件树点击阅读）。
///
/// 只允许技能目录内的路径；相对路径由文件树提供（`/` 分隔）。
pub fn skill_file_read(
    runtime: &HostRuntime,
    reference: String,
    path: String,
) -> Result<SkillFileView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let dir = manage::locate(&root, &reference).map_err(|err| err.to_string())?;

    let base = dir
        .canonicalize()
        .map_err(|err| CoreError::io(dir.clone(), err).to_string())?;
    let candidate = dir.join(&path);
    let real = candidate
        .canonicalize()
        .map_err(|err| CoreError::io(candidate.clone(), err).to_string())?;
    if !real.starts_with(&base) {
        return Err(format!("只能阅读技能目录内的文件：{path}"));
    }

    let bytes = std::fs::read(&real).map_err(|err| CoreError::io(real.clone(), err).to_string())?;
    let size = bytes.len() as u64;
    let (text, binary) = match String::from_utf8(bytes) {
        Ok(text) => (Some(text), false),
        Err(_) => (None, true),
    };
    Ok(SkillFileView {
        skill: reference.to_string(),
        path,
        binary,
        size,
        text,
    })
}

/// 写入或创建技能目录内的普通文件（供内置管理 Agent 或显式维护使用）。
pub fn skill_file_write(
    runtime: &HostRuntime,
    reference: String,
    path: String,
    content: String,
) -> Result<SkillFileWriteView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let (_, size) = manage::write_skill_file(&root, &reference, &path, content.as_bytes())
        .map_err(|err| err.to_string())?;
    Ok(SkillFileWriteView {
        skill: reference.to_string(),
        path,
        size,
        written: true,
    })
}

/// 删除技能目录内的普通文件（幂等；禁止删除入口文件 `SKILL.md`）。
pub fn skill_file_remove(
    runtime: &HostRuntime,
    reference: String,
    path: String,
) -> Result<SkillFileRemoveView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let removed =
        manage::remove_skill_file(&root, &reference, &path).map_err(|err| err.to_string())?;
    Ok(SkillFileRemoveView {
        skill: reference.to_string(),
        path,
        removed,
    })
}

/// 修改管理资料；未传的参数保持原值。
pub fn skill_set(
    runtime: &HostRuntime,
    reference: String,
    comment: Option<String>,
    tags: Option<Vec<String>>,
    agents: Option<SupportArg>,
    oses: Option<SupportArg>,
) -> Result<SkillSummary, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;

    let update = manage::MetaUpdate {
        comment: comment.map(|text| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }),
        tags,
        agents: agents.map(|arg| arg.to_decl()),
        oses: oses.map(|arg| arg.to_decl()),
    };
    manage::update_meta(&root, &reference, &update).map_err(|err| err.to_string())?;
    summary_of(&root, &reference)
}

/// 批量添加标签。
pub fn skill_tag_add(
    runtime: &HostRuntime,
    references: Vec<String>,
    tags: Vec<String>,
) -> Result<Vec<ManageItem>, String> {
    tag_batch(runtime, references, tags, true)
}

/// 批量移除标签。
pub fn skill_tag_detach(
    runtime: &HostRuntime,
    references: Vec<String>,
    tags: Vec<String>,
) -> Result<Vec<ManageItem>, String> {
    tag_batch(runtime, references, tags, false)
}

fn tag_batch(
    runtime: &HostRuntime,
    references: Vec<String>,
    tags: Vec<String>,
    add: bool,
) -> Result<Vec<ManageItem>, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let references: Vec<SkillRef> = references
        .iter()
        .map(|raw| parse_ref(raw))
        .collect::<Result<_, _>>()?;
    Ok(if add {
        manage::add_tags_many(&root, &references, &tags)
    } else {
        manage::detach_tags_many(&root, &references, &tags)
    })
}

/// 全库重命名标签（两域生效）。
pub fn skill_tag_rename(
    runtime: &HostRuntime,
    old: String,
    new: String,
) -> Result<TagRenameResult, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let affected = manage::rename_tag(&root, &old, &new).map_err(|err| err.to_string())?;
    Ok(TagRenameResult {
        from: old,
        to: new,
        affected,
    })
}

/// 全库删除标签关联（两域生效，不删除技能）。
pub fn skill_tag_remove(
    runtime: &HostRuntime,
    tag: String,
) -> Result<TagRemoveResult, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let affected = manage::remove_tag(&root, &tag).map_err(|err| err.to_string())?;
    Ok(TagRemoveResult { tag, affected })
}

/// 移动到一级分类（不改变技能名）。
pub fn skill_move(
    runtime: &HostRuntime,
    reference: String,
    category: Option<String>,
) -> Result<SkillSummary, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    manage::move_to_category(&root, &reference, category.as_deref())
        .map_err(|err| err.to_string())?;
    summary_of(&root, &reference)
}

/// 重命名一级分类目录（该分类下全部技能一并移动，技能名不变）。
pub fn skill_category_rename(
    runtime: &HostRuntime,
    domain: String,
    old: String,
    new: String,
) -> Result<CategoryRenameResult, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let domain = Domain::from_str(&domain).map_err(|err| err.to_string())?;
    let affected =
        manage::rename_category(&root, domain, &old, &new).map_err(|err| err.to_string())?;
    Ok(CategoryRenameResult {
        domain: domain.to_string(),
        from: old,
        to: new,
        affected,
    })
}

/// 列出已归档技能。
pub fn skill_archive_list(
    runtime: &HostRuntime,
    domain: Option<String>,
) -> Result<Vec<ArchivedSkill>, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let domain = match domain.as_deref() {
        Some(raw) => Some(Domain::from_str(raw).map_err(|err| err.to_string())?),
        None => None,
    };
    vault::list_archived(&root, domain).map_err(|err| err.to_string())
}

/// 归档技能：先卸载全部受管部署，成功后才移入归档目录。
pub fn skill_archive(
    runtime: &HostRuntime,
    references: Vec<String>,
) -> Result<SkillArchiveView, String> {
    let references = parse_refs(&references)?;
    let outcome = with_deploy(runtime, |service| service.archive_skills(&references))?;
    Ok(SkillArchiveView {
        archived: outcome.archived,
        cleanup: outcome.cleanup,
        errors: outcome.failures,
    })
}

/// 从归档还原到正常库（不重新部署）。
pub fn skill_archive_restore(
    runtime: &HostRuntime,
    references: Vec<String>,
) -> Result<SkillRestoreView, String> {
    let references = parse_refs(&references)?;
    let outcome = with_deploy(runtime, |service| service.restore_archived(&references))?;
    Ok(SkillRestoreView {
        restored: outcome.restored,
        errors: outcome.failures,
    })
}

/// 从归档永久删除。
pub fn skill_archive_delete(
    runtime: &HostRuntime,
    references: Vec<String>,
) -> Result<SkillArchiveDeleteView, String> {
    let references = parse_refs(&references)?;
    let outcome = with_deploy(runtime, |service| service.delete_archived(&references))?;
    Ok(SkillArchiveDeleteView {
        deleted: outcome.deleted,
        errors: outcome.failures,
    })
}

// ---------------------------------------------------------------------------
// 译文与覆盖层
// ---------------------------------------------------------------------------

fn translation_view(root: &Path, reference: &SkillRef) -> Result<TranslationView, String> {
    let dir = manage::locate(root, reference).map_err(|err| err.to_string())?;
    let text = read_translation(&dir).map_err(|err| err.to_string())?;
    let index = SkillIndex::build(root).map_err(|err| err.to_string())?;
    let stale = index
        .get(reference)
        .map(|entry| entry.translation_stale)
        .unwrap_or(false);
    Ok(TranslationView {
        skill: reference.to_string(),
        exists: text.is_some(),
        text,
        translation_stale: stale,
    })
}

/// 读取译文本体（无译文如实为空）。
pub fn skill_translation_get(
    runtime: &HostRuntime,
    reference: String,
) -> Result<TranslationView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    translation_view(&root, &reference)
}

/// 按当前原文保存译文并更新时效依据。
pub fn skill_translation_set(
    runtime: &HostRuntime,
    reference: String,
    content: String,
) -> Result<TranslationView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let dir = manage::locate(&root, &reference).map_err(|err| err.to_string())?;
    write_translation(&dir, &content).map_err(|err| err.to_string())?;
    translation_view(&root, &reference)
}

/// 删除译文。
pub fn skill_translation_remove(
    runtime: &HostRuntime,
    reference: String,
) -> Result<TranslationView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let dir = manage::locate(&root, &reference).map_err(|err| err.to_string())?;
    remove_translation(&dir).map_err(|err| err.to_string())?;
    translation_view(&root, &reference)
}

/// 列出覆盖层文件。
pub fn skill_overlay_list(
    runtime: &HostRuntime,
    reference: String,
) -> Result<Vec<OverlayEntryView>, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let dir = manage::locate(&root, &reference).map_err(|err| err.to_string())?;
    let entries = list_overlays(&dir).map_err(|err| err.to_string())?;
    Ok(entries
        .into_iter()
        .map(|entry| OverlayEntryView {
            agent: entry.agent,
            os: entry.os,
            path: entry.rel,
            size: entry.size,
        })
        .collect())
}

/// 读取一项覆盖层文件。
pub fn skill_overlay_get(
    runtime: &HostRuntime,
    reference: String,
    path: String,
    agent: Option<String>,
    os: Option<String>,
) -> Result<OverlayContentView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let dir = manage::locate(&root, &reference).map_err(|err| err.to_string())?;
    let bytes = read_overlay(&dir, agent.as_deref(), os.as_deref(), &path)
        .map_err(|err| err.to_string())?;

    let (text, binary, size) = match bytes {
        Some(bytes) => {
            let size = bytes.len() as u64;
            match String::from_utf8(bytes) {
                Ok(text) => (Some(text), false, size),
                Err(_) => (None, true, size),
            }
        }
        None => (None, false, 0),
    };
    Ok(OverlayContentView {
        skill: reference.to_string(),
        agent,
        os,
        path,
        exists: text.is_some() || binary,
        binary,
        size,
        text,
    })
}

/// 写入一项覆盖层文件。
pub fn skill_overlay_set(
    runtime: &HostRuntime,
    reference: String,
    path: String,
    content: String,
    agent: Option<String>,
    os: Option<String>,
) -> Result<OverlayWriteView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let dir = manage::locate(&root, &reference).map_err(|err| err.to_string())?;
    write_overlay(
        &dir,
        agent.as_deref(),
        os.as_deref(),
        &path,
        content.as_bytes(),
    )
    .map_err(|err| err.to_string())?;
    Ok(OverlayWriteView {
        skill: reference.to_string(),
        agent,
        os,
        path,
        written: true,
    })
}

/// 删除一项覆盖层文件。
pub fn skill_overlay_remove(
    runtime: &HostRuntime,
    reference: String,
    path: String,
    agent: Option<String>,
    os: Option<String>,
) -> Result<OverlayRemoveView, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let reference = parse_ref(&reference)?;
    let dir = manage::locate(&root, &reference).map_err(|err| err.to_string())?;
    let removed = remove_overlay(&dir, agent.as_deref(), os.as_deref(), &path)
        .map_err(|err| err.to_string())?;
    Ok(OverlayRemoveView {
        skill: reference.to_string(),
        agent,
        os,
        path,
        removed,
    })
}

// ---------------------------------------------------------------------------
// 维护任务
// ---------------------------------------------------------------------------

/// 生成技能维护任务说明：单项或多选，保留用户要求、库/技能路径、管理资料概况与已有部署；
/// 规范只引用配套维护 Skill。生成任务不改库、不部署、不上传。
pub fn skill_task(
    runtime: &HostRuntime,
    references: Vec<String>,
    requirement: Option<String>,
) -> Result<String, String> {
    let ctx = runtime.get()?;
    let root = root_of(&ctx)?;
    let refs: Vec<SkillRef> = references
        .iter()
        .map(|raw| parse_ref(raw))
        .collect::<Result<_, _>>()?;
    let index = SkillIndex::build(&root).map_err(|err| err.to_string())?;
    let deployments = ctx.state().deployments().map_err(|err| err.to_string())?;
    skill_manager_core::vault::tasks::skill_task(
        &root,
        &index,
        &deployments,
        &refs,
        requirement.as_deref(),
    )
    .map_err(|err| err.to_string())
}
