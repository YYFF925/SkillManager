//! 撤销部署与删库清理（T027）：撤销保留库内技能；删库与上游删除共用同一清理入口。
//!
//! 库内条目删除而副本暂停时，保留记录与 `target_path`，报告“库已删除、副本清理暂停”；
//! 不新增待删任务队列，也不自动丢弃本地副本（FR-022）。

use std::path::PathBuf;

use serde::Serialize;

use crate::deploy::compose::remove_path;
use crate::deploy::policy::is_hermes_pool_target;
use crate::domain::{Domain, SkillRef};
use crate::error::{CoreError, Result};
use crate::output::ItemError;
use crate::state::deployments::DeploymentStatus;

/// 取消共享的结果：迁移后的技能引用与被清理的另一域部署副本。
#[derive(Clone, Debug, Default, Serialize)]
pub struct SkillUnshareOutcome {
    pub skill: String,
    pub cleanup: Vec<DeployItemView>,
}

use super::apply::{
    DeployItemView, DeployReport, DeploymentService, SkillArchiveDeleteOutcome,
    SkillArchiveOutcome, SkillDeleteOutcome, SkillRestoreOutcome, dedup_targets,
};

impl DeploymentService<'_> {
    /// 批量撤销：技能 × 目标，逐项独立处理；撤销保留库内技能。
    pub fn undo(
        &self,
        references: &[SkillRef],
        targets: &[crate::domain::Target],
        discard_local_changes: bool,
    ) -> Result<DeployReport> {
        let targets = dedup_targets(targets);
        let mut report = DeployReport::default();
        for reference in references {
            for target in &targets {
                let target_str = target.as_str();
                let Some(record) =
                    self.state
                        .deployment(reference.domain, &reference.name, &target_str)?
                else {
                    report.push_failure(
                        ItemError::new("未部署到该目标（没有本机记录）")
                            .skill(reference.to_string())
                            .target(target_str),
                    );
                    continue;
                };

                let path = PathBuf::from(&record.target_path);
                let result = (|| -> Result<()> {
                    if self.is_locally_changed(&record, &path)? && !discard_local_changes {
                        return Err(CoreError::other(
                            "受管副本已被外部修改，撤销暂停；确认丢弃请加 --discard-local-changes",
                        ));
                    }
                    if is_hermes_pool_target(&record.target) {
                        self.remove_hermes_profile_copies(&reference.name)?;
                    }
                    remove_path(&path)?;
                    self.state
                        .delete_deployment(reference.domain, &reference.name, &target_str)
                        .map(|_| ())
                })();
                match result {
                    Ok(()) => report.push_item(DeployItemView {
                        skill: reference.to_string(),
                        target: target_str,
                        path: record.target_path.clone(),
                        action: "removed".to_string(),
                        status: DeploymentStatus::Ok.as_str().to_string(),
                        applied_overlays: Vec::new(),
                        message: None,
                    }),
                    Err(err) => report.push_failure(
                        ItemError::from_error(&err)
                            .skill(reference.to_string())
                            .target(target_str)
                            .path(record.target_path.clone()),
                    ),
                }
            }
        }
        Ok(report)
    }

    /// 删库清理（删库与上游删除共用）：逐项尝试移除副本，外改项保留记录并如实报告暂停。
    pub fn cleanup_deployments(&self, reference: &SkillRef) -> Result<DeployReport> {
        let mut report = DeployReport::default();
        for record in self
            .state
            .deployments_for(reference.domain, &reference.name)?
        {
            let path = PathBuf::from(&record.target_path);
            let result = (|| -> Result<()> {
                if self.is_locally_changed(&record, &path)? {
                    self.state
                        .upsert_deployment(&super::apply::paused_record(&record))?;
                    return Err(CoreError::other(
                        "库已删除、该副本清理暂停（副本已被外部修改）；请检查后继续清理",
                    ));
                }
                if is_hermes_pool_target(&record.target) {
                    self.remove_hermes_profile_copies(&record.name)?;
                }
                remove_path(&path)?;
                self.state
                    .delete_deployment(reference.domain, &record.name, &record.target)
                    .map(|_| ())
            })();
            match result {
                Ok(()) => report.push_item(DeployItemView {
                    skill: record.reference().to_string(),
                    target: record.target.clone(),
                    path: record.target_path.clone(),
                    action: "removed".to_string(),
                    status: DeploymentStatus::Ok.as_str().to_string(),
                    applied_overlays: Vec::new(),
                    message: None,
                }),
                Err(err) => report.push_failure(
                    ItemError::from_error(&err)
                        .skill(record.reference().to_string())
                        .target(record.target.clone())
                        .path(record.target_path.clone()),
                ),
            }
        }
        Ok(report)
    }

    /// `skill delete <ref>...`：删除库内条目并清理其受管部署。
    pub fn delete_skills(&self, references: &[SkillRef]) -> Result<SkillDeleteOutcome> {
        let index = self.index()?;
        let mut outcome = SkillDeleteOutcome::default();
        for reference in references {
            let Some(entry) = index.get(reference) else {
                outcome
                    .failures
                    .push(ItemError::new("技能不存在").skill(reference.to_string()));
                continue;
            };
            let dir = entry.dir.clone();
            if let Err(err) =
                std::fs::remove_dir_all(&dir).map_err(|err| CoreError::io(dir.clone(), err))
            {
                outcome.failures.push(
                    ItemError::new(format!("删除库内条目失败：{err}"))
                        .skill(reference.to_string())
                        .path(dir.display().to_string()),
                );
                continue;
            }
            outcome.deleted.push(reference.to_string());

            let cleanup = self.cleanup_deployments(reference)?;
            outcome.removed.extend(cleanup.items);
            outcome.paused.extend(cleanup.failures);
        }
        Ok(outcome)
    }

    /// 归档：先卸载该技能全部受管部署，任一项失败则不移入归档。
    pub fn archive_skills(&self, references: &[SkillRef]) -> Result<SkillArchiveOutcome> {
        let index = self.index()?;
        let mut outcome = SkillArchiveOutcome::default();
        for reference in references {
            let Some(entry) = index.get(reference) else {
                outcome
                    .failures
                    .push(ItemError::new("技能不存在").skill(reference.to_string()));
                continue;
            };
            match self.uninstall_all(reference) {
                Ok(removed) => outcome.cleanup.extend(removed),
                Err(err) => {
                    outcome
                        .failures
                        .push(ItemError::from_error(&err).skill(reference.to_string()));
                    continue;
                }
            }
            match crate::vault::move_to_archive(
                &self.vault_root,
                reference,
                entry.category.as_deref(),
            ) {
                Ok(_) => outcome.archived.push(reference.to_string()),
                Err(err) => outcome.failures.push(
                    ItemError::new(format!("已卸载受管部署，但移入归档失败：{err}"))
                        .skill(reference.to_string()),
                ),
            }
        }
        Ok(outcome)
    }

    /// 从归档还原到正常库，保留原分类与管理资料，不重新部署。
    pub fn restore_archived(&self, references: &[SkillRef]) -> Result<SkillRestoreOutcome> {
        let mut outcome = SkillRestoreOutcome::default();
        for reference in references {
            match crate::vault::restore_from_archive(&self.vault_root, reference) {
                Ok(_) => outcome.restored.push(reference.to_string()),
                Err(err) => outcome
                    .failures
                    .push(ItemError::from_error(&err).skill(reference.to_string())),
            }
        }
        Ok(outcome)
    }

    /// 从归档永久删除技能目录。
    pub fn delete_archived(&self, references: &[SkillRef]) -> Result<SkillArchiveDeleteOutcome> {
        let mut outcome = SkillArchiveDeleteOutcome::default();
        for reference in references {
            match crate::vault::delete_archived(&self.vault_root, reference) {
                Ok(_) => outcome.deleted.push(reference.to_string()),
                Err(err) => outcome
                    .failures
                    .push(ItemError::from_error(&err).skill(reference.to_string())),
            }
        }
        Ok(outcome)
    }

    /// 卸载该技能全部受管部署；任一项有本地外改或移除失败则整体失败，不移动库目录。
    fn uninstall_all(&self, reference: &SkillRef) -> Result<Vec<DeployItemView>> {
        let records = self
            .state
            .deployments_for(reference.domain, &reference.name)?;
        for record in &records {
            let path = PathBuf::from(&record.target_path);
            if self.is_locally_changed(record, &path)? {
                return Err(CoreError::other(
                    "受管副本已被外部修改，归档中止，避免出现已归档但仍安装的状态；请先处理该副本后再归档",
                ));
            }
        }
        let mut removed = Vec::new();
        for record in records {
            let path = PathBuf::from(&record.target_path);
            let target_str = record.target.clone();
            if is_hermes_pool_target(&target_str) {
                self.remove_hermes_profile_copies(&reference.name)?;
            }
            remove_path(&path)?;
            self.state
                .delete_deployment(reference.domain, &reference.name, &target_str)
                .map(|_| ())?;
            removed.push(DeployItemView {
                skill: reference.to_string(),
                target: target_str,
                path: record.target_path,
                action: "removed".to_string(),
                status: DeploymentStatus::Ok.as_str().to_string(),
                applied_overlays: Vec::new(),
                message: None,
            });
        }
        Ok(removed)
    }

    /// 取消共享（`skill unshare`）：将共享技能转为仅归属 `to`（`code` 或 `lobster`）。
    ///
    /// 先校验并卸载被放弃管理域的受管部署（任一项有本地外改则整体中止、不移动目录），
    /// 再迁移库目录与本机状态中的剩余部署/启用/检查记录。
    pub fn unshare_skill(
        &self,
        reference: &SkillRef,
        to: Domain,
    ) -> Result<SkillUnshareOutcome> {
        if reference.domain != Domain::Shared {
            return Err(CoreError::other(format!(
                "只能对共享技能执行取消共享：{reference}"
            )));
        }
        if to == Domain::Shared {
            return Err(CoreError::other(
                "取消共享的目标必须是编码库（code）或龙虾库（lobster）",
            ));
        }

        let index = self.index()?;
        let entry = index
            .get(reference)
            .ok_or_else(|| CoreError::SkillNotFound {
                domain: reference.domain.to_string(),
                name: reference.name.clone(),
            })?;

        let dropped = if to == Domain::Code {
            Domain::Lobster
        } else {
            Domain::Code
        };

        let target_ref = SkillRef {
            domain: to,
            name: entry.name.clone(),
        };
        crate::vault::manage::ensure_unique_name(
            &self.vault_root,
            to,
            &entry.name,
            Some(&entry.dir),
        )?;
        let target_dir = target_ref.dir_in(&self.vault_root, entry.category.as_deref());
        if target_dir.exists() {
            return Err(CoreError::DuplicateSkill {
                domain: to.to_string(),
                name: entry.name.clone(),
            });
        }

        let mut to_remove = Vec::new();
        for record in self.state.deployments_for(Domain::Shared, &entry.name)? {
            let parsed = record.target.parse::<crate::domain::Target>()?;
            let target_domain = self.resolver.domain_of(&parsed)?;
            if target_domain == dropped {
                to_remove.push(record);
            }
        }

        // 先全量检查被放弃域的副本是否被外部修改；任一项冲突则整体中止。
        for record in &to_remove {
            let path = PathBuf::from(&record.target_path);
            if self.is_locally_changed(record, &path)? {
                return Err(CoreError::other(format!(
                    "受管副本已被外部修改，取消共享已中止：{}（{}）；请先处理该副本后再取消共享",
                    record.target, record.target_path
                )));
            }
        }

        let mut cleanup = Vec::new();
        for record in to_remove {
            let path = PathBuf::from(&record.target_path);
            if is_hermes_pool_target(&record.target) {
                self.remove_hermes_profile_copies(&entry.name)?;
            }
            remove_path(&path)?;
            self.state
                .delete_deployment(Domain::Shared, &record.name, &record.target)?;
            cleanup.push(DeployItemView {
                skill: reference.to_string(),
                target: record.target,
                path: record.target_path,
                action: "removed".to_string(),
                status: DeploymentStatus::Ok.as_str().to_string(),
                applied_overlays: Vec::new(),
                message: None,
            });
        }
        if dropped == Domain::Lobster {
            self.state
                .remove_all_hermes_enables_for(Domain::Shared, &entry.name)?;
        }

        if let Some(parent) = target_dir.parent() {
            std::fs::create_dir_all(parent).map_err(|err| CoreError::io(parent, err))?;
        }
        std::fs::rename(&entry.dir, &target_dir)
            .map_err(|err| CoreError::io(target_dir.clone(), err))?;
        self.state
            .migrate_skill_domain(Domain::Shared, to, &entry.name)?;

        Ok(SkillUnshareOutcome {
            skill: target_ref.to_string(),
            cleanup,
        })
    }
}
