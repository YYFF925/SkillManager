//! Hermes 档案技能：发现、列表、明确启用/禁用与批量操作（T058）。
//!
//! 候选来自龙虾库（含共享技能）。具名档案独立合成实体副本，以本机启用名单管理。
//! default 使用普通部署记录。启停只影响当前档案，不写 Hermes 配置。
//! - 域与支持声明沿用 US3 的 `deploy::policy`（龙虾域；`hermes` Agent 维度）。

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::deploy::compose::hash_dir_excluding_sidecars;
use crate::deploy::compose::{compose_skill, write_profile_artifact};
use crate::deploy::policy::{self, Admission, HERMES_AGENT_KEY, is_hermes_pool_target};
use crate::deploy::{TargetResolver, current_os};
use crate::domain::{Domain, SkillRef, Target, names_equal, validate_skill_name};
use crate::error::{CoreError, Result};
use crate::state::StateStore;
use crate::vault::index::{CategoryFilter, SearchQuery, SkillEntry, SkillIndex};
use crate::vault::scan;

use super::disabled::{DisabledState, read_disabled};
use super::hermes_home;
use super::profiles::{ProfileInfo, discover_profiles, resolve_profile};

/// 档案目录中外来副本来历：本管理器创建的链接。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkState {
    Missing,
    /// 指向此路径的符号链接（可能是悬空链接）。
    Symlink(PathBuf),
    /// 真实目录或文件。
    Real,
}

pub(crate) fn link_state(path: &Path) -> LinkState {
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => LinkState::Missing,
        Err(_) => LinkState::Missing,
        Ok(meta) if meta.file_type().is_symlink() => {
            let target = std::fs::read_link(path).unwrap_or_default();
            LinkState::Symlink(target)
        }
        Ok(_) => LinkState::Real,
    }
}

/// 目录是否就是我们指向 default 共享副本的链接（按规范化路径比较）。
pub(crate) fn is_our_link(link: &Path, copy: &Path) -> bool {
    match link_state(link) {
        LinkState::Symlink(target) => same_path(&target, copy),
        _ => false,
    }
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

#[cfg(all(test, unix))]
pub(crate) fn create_dir_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(all(test, windows))]
pub(crate) fn create_dir_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    // Windows 上可能因缺少权限失败；失败时如实报错，不静默降级为复制。
    std::os::windows::fs::symlink_dir(target, link)
}

/// 单个档案的一体化视图。
#[derive(Clone, Debug, Serialize)]
pub struct ProfileView {
    pub name: String,
    pub display_name: Option<String>,
    pub kind: &'static str,
    pub path: String,
    pub skills_dir: String,
    pub enabled_count: usize,
}

/// 档案技能列表项。
#[derive(Clone, Debug, Serialize)]
pub struct ProfileSkillView {
    pub deployment_blocks: std::collections::BTreeMap<String, String>,
    pub name: String,
    pub domain: Domain,
    /// 库内引用（`lobster/<名>`）；不在库内为 None。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_skill: Option<String>,
    pub in_library: bool,
    /// default 存在受管副本，仅供展示，不是启用条件。
    pub in_default_pool: bool,
    pub enabled: bool,
    /// 档案自有、尚未收编（未受管）的技能。
    pub needs_adoption: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// 标签；空集合也必须出现，客户端按数组处理（不做缺字段猜测）。
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub agents: Option<Vec<String>>,
    pub oses: Option<Vec<String>>,
    pub has_translation: bool,
    pub translation_stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manager_error: Option<String>,
}

/// 某档案的技能列表结果。
#[derive(Clone, Debug, Serialize)]
pub struct ProfileSkillsView {
    pub profile: String,
    pub kind: &'static str,
    pub path: String,
    pub skills_dir: String,
    pub root: String,
    pub default_skills_dir: String,
    pub skills: Vec<ProfileSkillView>,
    pub total: usize,
    pub tag_candidates: Vec<String>,
    pub categories: Vec<String>,
    /// 档案 `config.yaml` 读取失败原因（不为空时启用状态不作有效结论）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_error: Option<String>,
}

/// 启用/禁用与收编的逐项结果。
#[derive(Clone, Debug, Serialize)]
pub struct HermesItem {
    pub name: String,
    pub ok: bool,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// 为具名档案按预设批量启用或禁用的结果。
#[derive(Clone, Debug, Serialize)]
pub struct HermesPresetOutcome {
    pub profile: String,
    pub preset_id: String,
    pub preset_name: String,
    pub enabled: bool,
    /// 本次新装到所选具名档案的数量。
    pub installed: usize,
    pub changed: usize,
    pub items: Vec<HermesItem>,
}

/// 档案服务：绑定 Hermes 根、SkillManagerVault 与本机状态。
pub struct HermesService<'a> {
    root: PathBuf,
    vault_root: Option<PathBuf>,
    resolver: &'a TargetResolver<'static>,
    state: &'a StateStore,
}

impl<'a> HermesService<'a> {
    pub fn read(
        &self,
        profile: &str,
        name: &str,
        file: Option<&str>,
    ) -> Result<crate::deploy::local_skills::LocalSkillRead> {
        validate_skill_name(name)?;
        let info = resolve_profile(self.root(), profile)?;
        let path = scan_skill_dirs(&info.skills_dir)
            .into_iter()
            .find(|(found, _)| names_equal(found, name))
            .map(|(_, path)| path)
            .ok_or_else(|| CoreError::other(format!("档案中没有该技能：{profile}/{name}")))?;
        crate::deploy::local_skills::read_skill_dir(&path, file)
    }

    pub fn new(
        root: PathBuf,
        vault_root: Option<PathBuf>,
        resolver: &'a TargetResolver<'static>,
        state: &'a StateStore,
    ) -> Self {
        Self {
            root,
            vault_root,
            resolver,
            state,
        }
    }

    /// 由本机上下文与本机状态构造服务：根按 [`hermes_home`] 解析
    /// （`HERMES_HOME` 环境变量 → 平台默认），与 `hermes:default` 部署目标同源。
    pub fn from_context(
        ctx: &'a crate::context::AppContext,
        resolver: &'a TargetResolver<'static>,
    ) -> Result<Self> {
        let root = Self::root_of(ctx, resolver)?;
        Ok(Self::new(
            root,
            ctx.vault_opt().map(|vault| vault.root().to_path_buf()),
            resolver,
            ctx.state(),
        ))
    }

    /// 解析本机 Hermes 根目录；不读任何可写设置键。
    fn root_of(
        _ctx: &'a crate::context::AppContext,
        resolver: &TargetResolver<'static>,
    ) -> Result<PathBuf> {
        Ok(hermes_home(resolver.home()))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn vault_root(&self) -> Option<&Path> {
        self.vault_root.as_deref()
    }

    pub(crate) fn resolver(&self) -> &'a TargetResolver<'static> {
        self.resolver
    }

    pub(crate) fn state(&self) -> &'a StateStore {
        self.state
    }

    /// default 档案的技能目录（共享副本所在）。
    pub fn default_skills_dir(&self) -> PathBuf {
        self.root.join("skills")
    }

    fn library(&self) -> Result<Option<SkillIndex>> {
        self.vault_root.as_ref().map(SkillIndex::build).transpose()
    }

    // -----------------------------------------------------------------------
    // profiles
    // -----------------------------------------------------------------------

    /// 发现本机现有档案（default 在前）。
    pub fn profiles(&self) -> Result<Vec<ProfileView>> {
        let mut out = Vec::new();
        for info in discover_profiles(&self.root) {
            let enabled_count = self.enabled_count(&info);
            out.push(ProfileView {
                name: info.name.clone(),
                display_name: info.display_name.clone(),
                kind: info.kind.as_str(),
                path: info.home.display().to_string(),
                skills_dir: info.skills_dir.display().to_string(),
                enabled_count,
            });
        }
        Ok(out)
    }

    /// 计数与列表一样只统计该档案已有、未被 Hermes 配置禁用的技能。
    fn enabled_count(&self, info: &ProfileInfo) -> usize {
        let disabled = read_disabled(&info.home);
        scan_skill_dirs(&info.skills_dir)
            .into_iter()
            .filter(|(name, _)| !disabled.contains(name))
            .count()
    }

    // -----------------------------------------------------------------------
    // list
    // -----------------------------------------------------------------------

    /// 列出某档案的技能（组合筛选，沿用库内分类/标签规则）。
    pub fn list(&self, profile: &str, query: &SearchQuery) -> Result<ProfileSkillsView> {
        let info = resolve_profile(&self.root, profile)?;
        let library = self.library()?;
        let mut skills = self.build_views(&info, library.as_ref())?;
        skills.sort_by(|a, b| {
            b.in_library
                .cmp(&a.in_library)
                .then_with(|| a.name.cmp(&b.name))
        });

        let tag_candidates = tag_candidates(&skills, &query.category);
        let categories = categories(&skills);
        let filtered: Vec<ProfileSkillView> = skills
            .into_iter()
            .filter(|view| matches_query(view, query))
            .collect();

        Ok(ProfileSkillsView {
            profile: info.name.clone(),
            kind: info.kind.as_str(),
            path: info.home.display().to_string(),
            skills_dir: info.skills_dir.display().to_string(),
            root: self.root.display().to_string(),
            default_skills_dir: self.default_skills_dir().display().to_string(),
            total: filtered.len(),
            skills: filtered,
            tag_candidates,
            categories,
            config_error: read_disabled(&info.home).error().map(str::to_string),
        })
    }

    /// 构造档案技能视图（含支持收窄警告/阻止）。
    fn build_views(
        &self,
        info: &ProfileInfo,
        library: Option<&SkillIndex>,
    ) -> Result<Vec<ProfileSkillView>> {
        let disabled = read_disabled(&info.home);
        let os = current_os();
        let enables = if info.is_default() {
            Vec::new()
        } else {
            self.state.hermes_enables(&info.name)?
        };
        let is_enabled = |domain: Domain, name: &str| -> bool {
            enables
                .iter()
                .any(|(d, n)| *d == domain && names_equal(n, name))
        };

        let default_dir = self.default_skills_dir();
        let scanned = scan_skill_dirs(&info.skills_dir);
        let pool: Vec<_> = self
            .state
            .deployments()?
            .into_iter()
            .filter(|record| is_hermes_pool_target(&record.target))
            .collect();
        let mut out = Vec::new();
        for entry in library
            .into_iter()
            .flat_map(SkillIndex::all)
            .filter(|entry| entry.domain.visible_in(Domain::Lobster))
        {
            let name = &entry.name;
            let path = info.skills_dir.join(name);
            let default_path = default_dir.join(name);
            let in_default = pool.iter().any(|record| {
                record.domain == entry.domain
                    && names_equal(&record.name, name)
                    && same_path(Path::new(&record.target_path), &default_path)
            }) && scan::is_skill_dir(&default_path);
            let managed = if info.is_default() {
                in_default
            } else {
                is_enabled(entry.domain, name)
            };
            let local = scanned.iter().find(|(found, _)| names_equal(found, name));
            let enabled = local.is_some() && !disabled.contains(name);
            let mut view = base_view(
                name.clone(),
                entry.domain,
                Some(entry),
                local.map(|(_, p)| p.display().to_string()),
                in_default,
                enabled,
                false,
            );
            apply_admission(&mut view, Some(entry), enabled, os);
            if !managed
                && local.is_some()
                && (info.is_default() || !is_our_link(&path, &default_path))
            {
                view.blocked = Some("档案内已有同名未受管技能，请先处理本机副本".into());
            } else if disabled.contains(name) {
                view.blocked = Some("请先在 Hermes 的 skills.disabled 中取消禁用".into());
            }
            out.push(view);
        }

        for (name, path) in scanned {
            if library.is_some_and(|index| index.get_in_view(Domain::Lobster, &name).is_some())
                || is_our_link(&path, &default_dir.join(&name))
            {
                continue;
            }
            let enabled = !disabled.contains(&name);
            out.push(base_view(
                name,
                Domain::Lobster,
                None,
                Some(path.display().to_string()),
                false,
                enabled,
                true,
            ));
        }

        Ok(out)
    }

    // -----------------------------------------------------------------------
    // enable / disable
    // -----------------------------------------------------------------------

    /// 单项、批量与预设共用逐项准入、安装和卸载逻辑。
    pub fn set_enabled(
        &self,
        profile: &str,
        names: &[String],
        enabled: bool,
    ) -> Result<Vec<HermesItem>> {
        let info = resolve_profile(&self.root, profile)?;
        self.change_skills(&info, names, enabled)
            .map(|(items, _)| items)
    }

    fn change_skills(
        &self,
        info: &ProfileInfo,
        names: &[String],
        enabled: bool,
    ) -> Result<(Vec<HermesItem>, usize)> {
        let library = self.library()?.ok_or_else(|| {
            CoreError::other("尚未接入 SkillManagerVault：档案启用需要库内技能内容")
        })?;
        let disabled = read_disabled(&info.home);
        let scanned = scan_skill_dirs(&info.skills_dir);
        let mut installed = 0;
        let mut items = Vec::new();
        for name in names {
            let result = self.set_one(info, &library, &disabled, &scanned, name, enabled);
            items.push(match result {
                Ok((item, added)) => {
                    installed += usize::from(added);
                    item
                }
                Err(err) => HermesItem {
                    name: name.clone(),
                    ok: false,
                    enabled: scanned.iter().any(|(n, _)| names_equal(n, name))
                        && !disabled.contains(name),
                    message: Some(err.to_string()),
                },
            });
        }
        Ok((items, installed))
    }

    fn set_one(
        &self,
        info: &ProfileInfo,
        library: &SkillIndex,
        disabled: &DisabledState,
        scanned: &[(String, PathBuf)],
        name: &str,
        enabled: bool,
    ) -> Result<(HermesItem, bool)> {
        validate_skill_name(name)?;
        let entry = library
            .get_in_view(Domain::Lobster, name)
            .ok_or_else(|| CoreError::other(format!("技能不在龙虾库：lobster/{name}")))?;
        let name = &entry.name;
        let dest = info.skills_dir.join(name);
        let default_path = self.default_skills_dir().join(name);
        let records = if info.is_default() {
            self.state
                .deployments_for(entry.domain, name)?
                .into_iter()
                .filter(|r| {
                    is_hermes_pool_target(&r.target) && same_path(Path::new(&r.target_path), &dest)
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let existing = if info.is_default() {
            !records.is_empty()
        } else {
            self.state.hermes_enabled(&info.name, entry.domain, name)?
        };
        let state = link_state(&dest);
        let legacy_link = !info.is_default() && is_our_link(&dest, &default_path);
        if (!existing
            && !legacy_link
            && (state != LinkState::Missing
                || scanned.iter().any(|(found, _)| names_equal(found, name))))
            || (matches!(state, LinkState::Symlink(_)) && !legacy_link)
        {
            return Err(CoreError::other(format!(
                "档案内已有同名未受管技能或链接，未改动：{}",
                dest.display()
            )));
        }
        let mut item = HermesItem {
            name: name.clone(),
            ok: true,
            enabled,
            message: None,
        };
        if !enabled {
            if info.is_default() {
                if existing {
                    crate::deploy::compose::remove_path(&dest)?;
                    for record in records {
                        self.state
                            .delete_deployment(entry.domain, name, &record.target)?;
                    }
                }
            } else {
                uninstall_profile_skill(&dest, &default_path, existing)?;
                self.state
                    .remove_hermes_enable(&info.name, entry.domain, name)?;
            }
            return Ok((item, false));
        }
        if let Some(reason) = disabled.error() {
            return Err(CoreError::other(format!(
                "档案配置读取失败，未改动：{reason}"
            )));
        }
        if disabled.contains(name) {
            return Err(CoreError::other(format!(
                "该档案的 Hermes 配置（skills.disabled）将 {name} 列为禁用；请在 Hermes 中取消禁用后再启用"
            )));
        }
        if let Admission::Unsupported(reason) =
            policy::support_admission(entry, &Target::HermesDefault, current_os())
        {
            if !existing {
                return Err(CoreError::other(format!("禁止新增启用：{reason}")));
            }
            item.message = Some(format!("支持范围已收窄，已有启用保留并警告：{reason}"));
        }
        let added = !scan::is_skill_dir(&dest);
        let (composed, _) = install_profile_copy(entry, &dest)?;
        if info.is_default() {
            let target = match records.first() {
                Some(record) => record.target.parse::<Target>()?,
                None => Target::HermesDefault,
            };
            self.state
                .upsert_deployment(&crate::deploy::apply::record_ok(
                    entry.domain,
                    name,
                    &target,
                    &dest,
                    &composed,
                    crate::deploy::apply::now_iso(),
                ))?;
        } else {
            self.state
                .set_hermes_enable(&info.name, entry.domain, name)?;
        }
        Ok((item, added))
    }

    /// 具名档案预设只安装或卸载该档案的成员。
    pub fn set_preset_enabled(
        &self,
        profile: &str,
        preset_id: &str,
        enabled: bool,
    ) -> Result<HermesPresetOutcome> {
        let info = resolve_profile(&self.root, profile)?;
        if info.is_default() {
            return Err(CoreError::other(
                "default 档案不支持预设启停；请使用预设部署/撤销维护 default",
            ));
        }
        let vault_root = self.vault_root.as_deref().ok_or_else(|| {
            CoreError::other("尚未接入 SkillManagerVault：档案预设需要库内技能内容")
        })?;
        let preset = crate::preset::manage::get(vault_root, Domain::Lobster, preset_id)?;
        let names: Vec<String> = preset.members.iter().map(|m| m.name.clone()).collect();
        let (items, installed) = self.change_skills(&info, &names, enabled)?;
        let changed = items.iter().filter(|item| item.ok).count();
        Ok(HermesPresetOutcome {
            profile: info.name,
            preset_id: preset.id,
            preset_name: preset.name,
            enabled,
            installed,
            changed,
            items,
        })
    }
}

/// 按 Hermes 和当前操作系统合成，始终以库为准，不从 default 读取内容。
pub(crate) fn install_profile_copy(
    entry: &SkillEntry,
    dest: &Path,
) -> Result<(crate::deploy::ComposedArtifact, bool)> {
    if let Some(reason) = &entry.manager_error {
        return Err(CoreError::other(format!("管理资料读取失败：{reason}")));
    }
    let composed = compose_skill(
        &entry.dir,
        Some(HERMES_AGENT_KEY),
        current_os(),
        entry.comment.as_deref(),
    )?;
    let changed = matches!(link_state(dest), LinkState::Symlink(_))
        || hash_dir_excluding_sidecars(dest)?.as_deref() != Some(composed.artifact_hash.as_str());
    if changed {
        write_profile_artifact(dest, &composed.files)?;
    }
    Ok((composed, changed))
}

/// 移除本管理器为具名档案安装的启用拷贝（实体目录或遗留符号链接）。
///
/// 启用记录存在则实体目录视为我们的拷贝；无记录的实体目录不删除。
fn uninstall_profile_skill(link: &Path, copy: &Path, in_state: bool) -> Result<()> {
    match link_state(link) {
        LinkState::Missing => Ok(()),
        LinkState::Symlink(_) if is_our_link(link, copy) => {
            std::fs::remove_file(link).map_err(|err| CoreError::io(link, err))
        }
        LinkState::Symlink(_) => Err(CoreError::other(format!(
            "档案内链接指向其他位置，未改动：{}",
            link.display()
        ))),
        LinkState::Real if in_state => {
            std::fs::remove_dir_all(link).map_err(|err| CoreError::io(link, err))
        }
        LinkState::Real => Err(CoreError::other(format!(
            "档案自有技能目录（非本管理器安装的副本），禁用不删除其内容：{}",
            link.display()
        ))),
    }
}

/// 仅在删除、归档或退出龙虾域时清理具名副本，撤销 default 不级联。
pub fn remove_named_profile_copies(
    state: &StateStore,
    hermes_root: &Path,
    reference: &SkillRef,
) -> Result<()> {
    if !reference.domain.visible_in(Domain::Lobster) {
        return Ok(());
    }
    let name = &reference.name;
    let copy = hermes_root.join("skills").join(name);
    for profile in state.hermes_profiles_enabling(reference.domain, name)? {
        if let Ok(info) = resolve_profile(hermes_root, &profile) {
            if !info.is_default() {
                uninstall_profile_skill(&info.skills_dir.join(name), &copy, true)?;
            }
        }
        state.remove_hermes_enable(&profile, reference.domain, name)?;
    }
    Ok(())
}

/// 构造一个基础视图（不含支持收窄结论）。
fn base_view(
    name: String,
    domain: Domain,
    entry: Option<&SkillEntry>,
    path: Option<String>,
    in_default_pool: bool,
    enabled: bool,
    needs_adoption: bool,
) -> ProfileSkillView {
    match entry {
        Some(entry) => ProfileSkillView {
            deployment_blocks: entry.deployment_blocks(),
            name,
            domain,
            library_skill: Some(entry.reference().to_string()),
            in_library: true,
            in_default_pool,
            enabled,
            needs_adoption,
            path,
            comment: entry.comment.clone(),
            category: entry.category.clone(),
            tags: entry.tags.clone(),
            description: entry.description.clone(),
            agents: entry.agents.clone(),
            oses: entry.oses.clone(),
            has_translation: entry.has_translation,
            translation_stale: entry.translation_stale,
            warning: None,
            blocked: None,
            manager_error: entry.manager_error.clone(),
        },
        None => ProfileSkillView {
            deployment_blocks: Default::default(),
            name,
            domain,
            library_skill: None,
            in_library: false,
            in_default_pool,
            enabled,
            needs_adoption,
            path: path.clone(),
            comment: None,
            category: None,
            tags: Vec::new(),
            description: path
                .as_deref()
                .and_then(|value| scan::read_frontmatter(Path::new(value)).description),
            agents: None,
            oses: None,
            has_translation: false,
            translation_stale: false,
            warning: None,
            blocked: None,
            manager_error: None,
        },
    }
}

/// 支持声明结论：已有启用保留并警告；未启用时禁止新增。
fn apply_admission(
    view: &mut ProfileSkillView,
    entry: Option<&SkillEntry>,
    enabled: bool,
    os: &str,
) {
    let Some(entry) = entry else {
        return;
    };
    if let Admission::Unsupported(reason) =
        policy::support_admission(entry, &Target::HermesDefault, os)
    {
        if enabled {
            view.warning = Some(format!("支持范围已收窄，已有启用保留并警告：{reason}"));
        } else {
            view.blocked = Some(format!("禁止新增启用：{reason}"));
        }
    }
}

/// 扫描档案技能目录（递归；命中入口文件即不向下递归；跳过点目录与 `.git`）。
pub(crate) fn scan_skill_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    collect(dir, &mut out);
    out
}

fn collect(dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == ".git" {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if scan::is_skill_dir(&path) {
            out.push((name, path));
            continue;
        }
        collect(&path, out);
    }
}

// ---------------------------------------------------------------------------
// 组合筛选（沿用库内分类联动标签规则）
// ---------------------------------------------------------------------------

fn matches_query(view: &ProfileSkillView, query: &SearchQuery) -> bool {
    match &query.category {
        CategoryFilter::All => {}
        CategoryFilter::Uncategorized => {
            if view.category.is_some() {
                return false;
            }
        }
        CategoryFilter::Named(name) => {
            if view.category.as_deref() != Some(name.as_str()) {
                return false;
            }
        }
    }

    if let Some(needle) = query
        .query
        .as_ref()
        .map(|text| text.trim().to_lowercase())
        .filter(|text| !text.is_empty())
    {
        let mut haystack = view.name.clone();
        for extra in [
            view.description.as_deref(),
            view.comment.as_deref(),
            view.category.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            haystack.push('\n');
            haystack.push_str(extra);
        }
        for tag in &view.tags {
            haystack.push('\n');
            haystack.push_str(tag);
        }
        if !haystack.to_lowercase().contains(&needle) {
            return false;
        }
    }

    if query.require_untagged {
        return view.tags.is_empty();
    }
    query.tags.is_empty()
        || query
            .tags
            .iter()
            .all(|tag| view.tags.iter().any(|item| item == tag))
}

/// 分类联动的标签候选：只含所选分类内实际出现的标签。
fn tag_candidates(views: &[ProfileSkillView], category: &CategoryFilter) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for view in views {
        let matches = match category {
            CategoryFilter::All => true,
            CategoryFilter::Uncategorized => view.category.is_none(),
            CategoryFilter::Named(name) => view.category.as_deref() == Some(name.as_str()),
        };
        if !matches {
            continue;
        }
        for tag in &view.tags {
            if !tags.iter().any(|existing| existing == tag) {
                tags.push(tag.clone());
            }
        }
    }
    tags.sort();
    tags
}

fn categories(views: &[ProfileSkillView]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for view in views {
        if let Some(category) = &view.category {
            if !out.iter().any(|existing| existing == category) {
                out.push(category.clone());
            }
        }
    }
    out.sort();
    out
}

/// 供 CLI/Tauri 表示：某 Agent 维度键（档案技能沿用 hermes）。
pub fn hermes_agent_key() -> &'static str {
    HERMES_AGENT_KEY
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::StateStore;

    #[test]
    fn link_state_and_our_link_detection() {
        let dir = tempfile::TempDir::new().unwrap();
        let copy = dir.path().join("copy");
        std::fs::create_dir_all(&copy).unwrap();
        let link = dir.path().join("link");

        assert_eq!(link_state(&link), LinkState::Missing);
        create_dir_symlink(&copy, &link).unwrap();
        assert!(is_our_link(&link, &copy));
        assert!(!is_our_link(&link, &dir.path().join("other")));

        let real = dir.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        assert_eq!(link_state(&real), LinkState::Real);
    }

    #[test]
    fn direct_install_and_disable_without_default_or_other_profiles() {
        let home = tempfile::TempDir::new().unwrap();
        let root = home.path().join("hermes");
        let vault = home.path().join("vault");
        for id in ["a", "b"] {
            let dir = root.join("profiles").join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("config.yaml"), "model: test\n").unwrap();
        }
        let local = root.join("profiles/a/skills/aaa");
        for dir in [
            vault.join("lobster/zulu"),
            vault.join("shared/middle"),
            vault.join("code/code-only"),
            local.clone(),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("SKILL.md"), "# test\n").unwrap();
        }
        let state = StateStore::open_in_memory().unwrap();
        let resolver = TargetResolver::new(
            home.path(),
            crate::deploy::targets::AgentCatalog::embedded(),
        );
        let service = HermesService::new(root.clone(), Some(vault), &resolver, &state);
        let list = service.list("a", &SearchQuery::default()).unwrap();
        assert_eq!(
            list.skills
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["middle", "zulu", "aaa"]
        );
        assert!(list.skills[2].needs_adoption);
        assert!(!list.skills[1].enabled && !list.skills[1].in_default_pool);
        let names = ["zulu".to_owned(), "middle".to_owned()];
        let copy = root.join("profiles/a/skills/zulu");
        assert!(!copy.exists());
        assert!(
            service
                .set_enabled("a", &names, true)
                .unwrap()
                .iter()
                .all(|i| i.ok)
        );
        assert!(copy.join("SKILL.md").is_file() && !copy.is_symlink());
        assert!(!root.join("skills").exists() && !root.join("profiles/b/skills").exists());
        assert!(state.deployments().unwrap().is_empty());
        assert!(
            service
                .set_enabled("default", &names, true)
                .unwrap()
                .iter()
                .all(|i| i.ok)
        );
        assert!(root.join("skills/zulu/SKILL.md").exists());
        assert!(
            service
                .set_enabled("default", &names, false)
                .unwrap()
                .iter()
                .all(|i| i.ok)
        );
        assert!(copy.exists());
        assert!(
            service
                .set_enabled("a", &names, false)
                .unwrap()
                .iter()
                .all(|i| i.ok)
        );
        assert!(!copy.exists() && local.exists());
        assert!(state.hermes_enables("a").unwrap().is_empty());
    }

    #[test]
    fn query_matching_and_tag_linkage() {
        let view = ProfileSkillView {
            deployment_blocks: Default::default(),
            name: "alpha".to_string(),
            domain: Domain::Lobster,
            library_skill: Some("lobster/alpha".to_string()),
            in_library: true,
            in_default_pool: true,
            enabled: true,
            needs_adoption: false,
            path: None,
            comment: Some("服务器管理".to_string()),
            category: Some("运维".to_string()),
            tags: vec!["ops".to_string(), "net".to_string()],
            description: Some("管理服务器".to_string()),
            agents: None,
            oses: None,
            has_translation: false,
            translation_stale: false,
            warning: None,
            blocked: None,
            manager_error: None,
        };
        assert!(matches_query(&view, &SearchQuery::default()));
        assert!(matches_query(
            &view,
            &SearchQuery {
                query: Some("服务器".to_string()),
                ..Default::default()
            }
        ));
        assert!(!matches_query(
            &view,
            &SearchQuery {
                category: CategoryFilter::Named("其他".to_string()),
                ..Default::default()
            }
        ));
        assert!(matches_query(
            &view,
            &SearchQuery {
                tags: vec!["ops".to_string()],
                ..Default::default()
            }
        ));
        assert_eq!(
            tag_candidates(&[view], &CategoryFilter::Named("运维".to_string())),
            vec!["net".to_string(), "ops".to_string()]
        );
    }

    #[test]
    fn view_serializes_empty_tags_as_array() {
        // 客户端按数组处理 tags；空集合也必须出现，不能因缺字段崩溃（真实 webview 曾因此空白）。
        let view = ProfileSkillView {
            deployment_blocks: Default::default(),
            name: "alpha".to_string(),
            domain: Domain::Lobster,
            library_skill: None,
            in_library: false,
            in_default_pool: false,
            enabled: false,
            needs_adoption: true,
            path: Some("/tmp/alpha".to_string()),
            comment: None,
            category: None,
            tags: Vec::new(),
            description: None,
            agents: None,
            oses: None,
            has_translation: false,
            translation_stale: false,
            warning: None,
            blocked: None,
            manager_error: None,
        };
        let value = serde_json::to_value(&view).unwrap();
        assert_eq!(value["tags"], serde_json::json!([]), "{value}");
    }

    #[test]
    fn set_preset_enabled_rejects_default_and_missing_vault() {
        let home = tempfile::TempDir::new().unwrap();
        let root = home.path().join(".hermes");
        std::fs::create_dir_all(root.join("skills")).unwrap();
        std::fs::create_dir_all(root.join("profiles/blank")).unwrap();
        std::fs::write(root.join("profiles/blank/config.yaml"), "model: test\n").unwrap();

        let state = StateStore::open_in_memory().unwrap();
        let catalog = crate::deploy::targets::AgentCatalog::embedded();
        let resolver = TargetResolver::new(home.path(), catalog);
        let service = HermesService::new(root, None, &resolver, &state);

        let default_err = service
            .set_preset_enabled("default", "ops", true)
            .unwrap_err();
        assert!(default_err.to_string().contains("default"), "{default_err}");

        let vault_err = service
            .set_preset_enabled("blank", "ops", true)
            .unwrap_err();
        assert!(
            vault_err.to_string().contains("SkillManagerVault"),
            "{vault_err}"
        );
    }
}
