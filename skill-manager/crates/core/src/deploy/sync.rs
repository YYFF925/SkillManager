//! 同步已有部署（T027）：只处理本机已有记录，不新增目标。
//!
//! 以 SkillManagerVault 为唯一真值，直接按库内合成产物覆盖本机受管副本并刷新状态。

use std::path::PathBuf;

use crate::deploy::compose::{compose_skill, hash_dir, write_artifact};
use crate::deploy::policy::{self, Admission};
use crate::domain::{SkillRef, Target};
use crate::error::Result;
use crate::output::ItemError;
use crate::state::deployments::DeploymentRecord;
use crate::state::deployments::DeploymentStatus;
use crate::vault::index::SkillIndex;

use super::apply::{
    DeployItemView, DeployReport, DeploymentService, PairOutcome, record_ok, record_selected,
};

impl DeploymentService<'_> {
    /// 同步已有部署；`reference`/`target` 用于收窄范围。
    pub fn sync(
        &self,
        reference: Option<&SkillRef>,
        target: Option<&Target>,
        _overwrite_local: bool,
    ) -> Result<DeployReport> {
        let index = self.index()?;
        let mut report = DeployReport::default();
        if let Some(reference) = reference {
            if index.get(reference).is_none() {
                report.push_failure(
                    ItemError::new("技能不存在，无法同步").skill(reference.to_string()),
                );
                return Ok(report);
            }
        }
        let references: Vec<SkillRef> = reference.cloned().into_iter().collect();
        let mut matched = 0usize;
        for record in self.state.deployments()? {
            if reference.is_some() && !record_selected(&record, &references) {
                continue;
            }
            if let Some(target) = target {
                if record.target != target.as_str() {
                    continue;
                }
            }
            matched += 1;
            match self.sync_record(&index, &record) {
                Ok(PairOutcome::Done(item)) => report.push_item(item),
                Ok(PairOutcome::Failed(error)) => report.push_failure(error),
                Err(err) => report.push_failure(
                    ItemError::from_error(&err)
                        .skill(record.reference().to_string())
                        .target(record.target.clone())
                        .path(record.target_path.clone()),
                ),
            }
        }
        // 具名副本可以没有任何 default 部署记录，独立按本机启用名单刷新。
        if target.is_none() {
            self.sync_named_profiles(&index, reference, &mut report)?;
        }
        // 仅 `--ref` 且技能存在、但本机还没有部署记录：空成功（上游更新后刷新已有副本时合法）。
        // 带 `--target` 却一条都匹配不到：失败，避免 Agent 把空操作当成已同步。
        if matched == 0 {
            if let Some(target) = target {
                let mut error = ItemError::new("没有匹配的部署记录").target(target.as_str());
                if let Some(reference) = reference {
                    error = error.skill(reference.to_string());
                }
                report.push_failure(error);
            }
        }
        Ok(report)
    }

    fn sync_named_profiles(
        &self,
        index: &SkillIndex,
        reference: Option<&SkillRef>,
        report: &mut DeployReport,
    ) -> Result<()> {
        use crate::hermes::enables::{LinkState, install_profile_copy, is_our_link, link_state};
        let root = crate::hermes::hermes_home(self.resolver.home());
        for profile in crate::hermes::discover_profiles(&root)
            .into_iter()
            .filter(|p| !p.is_default())
        {
            for (domain, name) in self.state.hermes_enables(&profile.name)? {
                let skill = SkillRef { domain, name };
                if !domain.visible_in(crate::domain::Domain::Lobster)
                    || reference.is_some_and(|r| !super::apply::refs_match(r, &skill))
                {
                    continue;
                }
                let target = format!("hermes:{}", profile.name);
                let Some(entry) = index.get(&skill) else {
                    report.push_failure(
                        ItemError::new("库内技能不存在，未刷新档案副本")
                            .skill(skill.to_string())
                            .target(target),
                    );
                    continue;
                };
                let dest = profile.skills_dir.join(&entry.name);
                let path = dest.display().to_string();
                let state = link_state(&dest);
                if matches!(state, LinkState::Symlink(_))
                    && !is_our_link(&dest, &root.join("skills").join(&entry.name))
                {
                    report.push_failure(
                        ItemError::new("档案内链接指向其他位置，未改动")
                            .skill(skill.to_string())
                            .target(target)
                            .path(path),
                    );
                    continue;
                }
                match install_profile_copy(entry, &dest) {
                    Ok((composed, changed)) => report.push_item(DeployItemView {
                        skill: skill.to_string(),
                        target,
                        path,
                        action: if !changed {
                            "unchanged"
                        } else if state == LinkState::Missing {
                            "deployed"
                        } else {
                            "updated"
                        }
                        .into(),
                        status: DeploymentStatus::Ok.as_str().into(),
                        applied_overlays: composed.applied_overlays,
                        message: match policy::support_admission(
                            entry,
                            &Target::HermesDefault,
                            self.os(),
                        ) {
                            Admission::Allowed => composed.comment_note,
                            Admission::Unsupported(reason) => {
                                Some(format!("支持范围已收窄，已有启用保留并警告：{reason}"))
                            }
                        },
                    }),
                    Err(err) => report.push_failure(
                        ItemError::from_error(&err)
                            .skill(skill.to_string())
                            .target(target)
                            .path(path),
                    ),
                }
            }
        }
        Ok(())
    }

    fn sync_record(&self, index: &SkillIndex, record: &DeploymentRecord) -> Result<PairOutcome> {
        let reference = record.reference();
        let Some(entry) = index.get(&reference) else {
            return Ok(PairOutcome::Failed(
                ItemError::new("库内技能不存在，无法同步；可用 deploy undo 删除该副本并清理记录")
                    .skill(reference.to_string())
                    .target(record.target.clone())
                    .path(record.target_path.clone()),
            ));
        };
        let Ok(target) = record.target.parse::<Target>() else {
            return Ok(PairOutcome::Failed(
                ItemError::new(format!("部署目标标识无法解析：{}", record.target))
                    .skill(reference.to_string())
                    .target(record.target.clone()),
            ));
        };

        let composed = compose_skill(
            &entry.dir,
            policy::agent_dimension(&target),
            self.os(),
            entry.comment.as_deref(),
        )?;
        // 目标目录设置后来改变仍按记录定位原副本。
        let copy_path = PathBuf::from(&record.target_path);
        let hermes = policy::is_hermes_pool_target(&record.target);
        let actual = if hermes {
            super::compose::hash_dir_excluding_sidecars(&copy_path)?
        } else {
            hash_dir(&copy_path)?
        };

        let warning = match policy::support_admission(entry, &target, self.os()) {
            Admission::Allowed => None,
            Admission::Unsupported(reason) => {
                Some(format!("支持范围已收窄，已有部署保留并警告：{reason}"))
            }
        };

        let already_current = actual.as_deref() == Some(composed.artifact_hash.as_str());
        let action = if already_current {
            "unchanged"
        } else if actual.is_some() {
            "updated"
        } else {
            "deployed"
        };
        if !already_current {
            if hermes {
                super::compose::write_profile_artifact(&copy_path, &composed.files)?;
            } else {
                write_artifact(&copy_path, &composed.files)?;
            }
        }

        let mut message = warning;
        if let Some(note) = &composed.comment_note {
            message = Some(match message {
                Some(existing) => format!("{existing}\n{note}"),
                None => note.clone(),
            });
        }
        self.state.upsert_deployment(&record_ok(
            entry.domain,
            &entry.name,
            &target,
            &copy_path,
            &composed,
            super::apply::now_iso(),
        ))?;
        Ok(PairOutcome::Done(DeployItemView {
            skill: reference.to_string(),
            target: record.target.clone(),
            path: copy_path.display().to_string(),
            action: action.to_string(),
            status: DeploymentStatus::Ok.as_str().to_string(),
            applied_overlays: composed.applied_overlays,
            message,
        }))
    }
}
