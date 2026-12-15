//! 底层共享技能（`shared/`）单一真值行为与隔离边界测试。
//!
//! 覆盖：vault 扫描与两库可见性、重名冲突矩阵、`promote_to_shared` 升级、
//! `unshare_skill` 取消共享及本地变更原子中止、双域部署与同步、归档与删除、
//! 分类重命名联动、复制拒绝、预设按视图归属拆分。

use std::path::PathBuf;

use skill_manager_core::deploy::targets::{AgentCatalog, TargetResolver};
use skill_manager_core::deploy::DeploymentService;
use skill_manager_core::domain::{Domain, SkillRef, Target};
use skill_manager_core::preset::manage as preset_manage;
use skill_manager_core::state::upstream_checks::UpstreamCheckRecord;
use skill_manager_core::state::StateStore;
use skill_manager_core::vault::archive::list_archived;
use skill_manager_core::vault::index::{CategoryFilter, SearchQuery, SkillIndex};
use skill_manager_core::vault::{copy_skill, create_skill, manage, promote_to_shared};

struct Env {
    _root: tempfile::TempDir,
    vault: PathBuf,
    _home: PathBuf,
    state: StateStore,
    resolver: TargetResolver<'static>,
}

impl Env {
    fn new() -> Self {
        let root = tempfile::TempDir::new().unwrap();
        let vault = root.path().join("vault");
        let state_dir = root.path().join("state");
        let home = root.path().join("home");
        for dir in [&vault, &state_dir, &home] {
            std::fs::create_dir_all(dir).unwrap();
        }
        // 预先创建目标目录以便检测/解析。
        std::fs::create_dir_all(home.join(".codex/skills")).unwrap();
        std::fs::create_dir_all(home.join(".openclaw/skills")).unwrap();
        std::fs::create_dir_all(home.join(".hermes/skills")).unwrap();
        let state = StateStore::open(&state_dir).unwrap();
        let resolver = TargetResolver::new(&home, AgentCatalog::embedded());
        Self {
            _root: root,
            vault,
            _home: home,
            state,
            resolver,
        }
    }

    fn service(&self) -> DeploymentService<'_> {
        DeploymentService::new(self.vault.clone(), &self.resolver, &self.state)
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.vault.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    fn skill(&self, domain: &str, category: Option<&str>, name: &str, body: &str) -> PathBuf {
        let rel = match category {
            Some(c) => format!("{domain}/{c}/{name}"),
            None => format!("{domain}/{name}"),
        };
        self.write(&format!("{rel}/SKILL.md"), body);
        self.vault.join(rel)
    }

    fn deploy_target(&self, name: &str, target: &Target) -> PathBuf {
        let dir = self.resolver.resolve(target).unwrap().path;
        PathBuf::from(dir).join(name)
    }
}

#[test]
fn shared_skill_appears_in_both_libraries_with_single_source_of_truth() {
    let env = Env::new();
    env.skill("code", Some("工具"), "only-code", "---\nname: only-code\n---\n# Code\n");
    env.skill("lobster", Some("家庭"), "only-lobster", "---\nname: only-lobster\n---\n# Lobster\n");
    env.skill("shared", Some("通用"), "shared-cred", "---\nname: shared-cred\n---\n# Shared\n");
    env.write(
        "shared/通用/shared-cred/.manager/meta.yaml",
        "tags: [凭据]\ncomment: 跨库凭据\n",
    );

    let index = SkillIndex::build(&env.vault).unwrap();

    let code_results = index.search(&SearchQuery {
        domain: Some(Domain::Code),
        ..SearchQuery::default()
    });
    assert!(code_results.iter().any(|e| e.domain == Domain::Shared && e.name == "shared-cred"));
    assert!(code_results.iter().any(|e| e.domain == Domain::Code && e.name == "only-code"));
    assert!(!code_results.iter().any(|e| e.name == "only-lobster"));

    let lobster_results = index.search(&SearchQuery {
        domain: Some(Domain::Lobster),
        ..SearchQuery::default()
    });
    assert!(lobster_results.iter().any(|e| e.domain == Domain::Shared && e.name == "shared-cred"));
    assert!(lobster_results.iter().any(|e| e.domain == Domain::Lobster && e.name == "only-lobster"));
    assert!(!lobster_results.iter().any(|e| e.name == "only-code"));

    // 分类与标签候选在两库均包含共享技能贡献。
    assert!(index.categories(Some(Domain::Code)).contains(&"通用".to_string()));
    assert!(index.categories(Some(Domain::Lobster)).contains(&"通用".to_string()));
    assert!(index
        .tag_candidates(Some(Domain::Code), &CategoryFilter::All)
        .contains(&"凭据".to_string()));
    assert!(index
        .tag_candidates(Some(Domain::Lobster), &CategoryFilter::All)
        .contains(&"凭据".to_string()));

    // `get_in_view` 按视角解析到 `shared/shared-cred`。
    let via_code = index.get_in_view(Domain::Code, "shared-cred").unwrap();
    let via_lobster = index.get_in_view(Domain::Lobster, "shared-cred").unwrap();
    assert_eq!(via_code.domain, Domain::Shared);
    assert_eq!(via_lobster.domain, Domain::Shared);
}

#[test]
fn uniqueness_matrix_allows_code_lobster_overlap_but_blocks_shared_collisions() {
    let env = Env::new();
    env.skill("code", None, "twin", "# twin code\n");
    env.skill("lobster", None, "twin", "# twin lobster\n");
    env.skill("shared", None, "common-skill", "# shared\n");

    // 1. code 与 lobster 已有非共享同名可共存；创建到另一域非共享允许。
    assert!(manage::ensure_unique_name(&env.vault, Domain::Code, "ONLY-IN-LOBSTER", None).is_ok());

    // 2. shared 不能与 code、lobster 或 shared 中任意已有技能（大小写不敏感）重名。
    assert!(manage::ensure_unique_name(&env.vault, Domain::Shared, "TWIN", None).is_err());
    assert!(manage::ensure_unique_name(&env.vault, Domain::Shared, "Common-Skill", None).is_err());
    assert!(create_skill(
        &env.vault,
        &SkillRef { domain: Domain::Shared, name: "twin".into() },
        None,
        None,
        &[],
    )
    .is_err());

    // 3. shared 已存在同名时，往 code 或 lobster 创建或复制必须被阻止。
    assert!(create_skill(
        &env.vault,
        &SkillRef { domain: Domain::Code, name: "COMMON-SKILL".into() },
        None,
        None,
        &[],
    )
    .is_err());
    assert!(create_skill(
        &env.vault,
        &SkillRef { domain: Domain::Lobster, name: "common-skill".into() },
        None,
        None,
        &[],
    )
    .is_err());

    // 4. `copy_skill` 拒绝以 `shared` 作为来源或目标。
    assert!(copy_skill(
        &env.vault,
        &SkillRef { domain: Domain::Shared, name: "common-skill".into() },
        Domain::Code,
        None,
    )
    .is_err());
    assert!(copy_skill(
        &env.vault,
        &SkillRef { domain: Domain::Code, name: "twin".into() },
        Domain::Shared,
        None,
    )
    .is_err());
}

#[test]
fn promote_to_shared_moves_dir_migrates_sqlite_and_blocks_opposite_collision() {
    let env = Env::new();
    env.skill("code", Some("效率"), "promotable", "---\nname: promotable\n---\n# body\n");
    env.write(
        "code/效率/promotable/.manager/meta.yaml",
        "comment: 可共享\ntags: [效率]\n",
    );
    // 已有编码域部署记录、上游检查记录与 Hermes 启用记录。
    let codex_target = Target::Agent { key: "codex".into() };
    env.service()
        .deploy_to(
            &[SkillRef { domain: Domain::Code, name: "promotable".into() }],
            &[codex_target.clone()],
        )
        .unwrap();
    env.state
        .upsert_upstream_check(&UpstreamCheckRecord {
            repo: "https://example.com/repo.git".into(),
            domain: Domain::Code,
            name: "promotable".into(),
            remote_version: Some("abc1234".into()),
            checked_at: Some("2026-12-15T00:00:00Z".into()),
            result: Some("up_to_date".into()),
        })
        .unwrap();

    // 升级为共享。
    let promoted = promote_to_shared(
        &env.vault,
        &env.state,
        &SkillRef { domain: Domain::Code, name: "promotable".into() },
    )
    .unwrap();
    assert_eq!(promoted.domain, Domain::Shared);
    assert!(!env.vault.join("code/效率/promotable").exists());
    assert!(env.vault.join("shared/效率/promotable/.manager/meta.yaml").is_file());

    // SQLite 部署与上游状态已原子迁移到 `shared`。
    assert!(env.state.deployment(Domain::Code, "promotable", "agent:codex").unwrap().is_none());
    let shared_dep = env
        .state
        .deployment(Domain::Shared, "promotable", "agent:codex")
        .unwrap()
        .expect("部署记录应迁移到 shared");
    assert_eq!(shared_dep.domain, Domain::Shared);

    let checks = env.state.upstream_checks().unwrap();
    assert!(checks.iter().any(|c| c.domain == Domain::Shared && c.name == "promotable"));
    assert!(!checks.iter().any(|c| c.domain == Domain::Code && c.name == "promotable"));

    // 另一库存在同名时升级被阻止。
    env.skill("code", None, "clash", "# c\n");
    env.skill("lobster", None, "CLASH", "# l\n");
    assert!(promote_to_shared(
        &env.vault,
        &env.state,
        &SkillRef { domain: Domain::Code, name: "clash".into() },
    )
    .is_err());
    assert!(env.vault.join("code/clash").is_dir());
    assert!(!env.vault.join("shared/clash").exists());
}

#[test]
fn dual_domain_deploy_sync_archive_restore_and_delete() {
    let env = Env::new();
    env.skill("shared", Some("通用"), "multi-tool", "---\nname: multi-tool\n---\n# v1\n");
    let shared_ref = SkillRef { domain: Domain::Shared, name: "multi-tool".into() };
    let codex = Target::Agent { key: "codex".into() };
    let openclaw = Target::Agent { key: "openclaw".into() };

    // 可同时部署到编码与龙虾两域目标。
    let report = env.service().deploy_to(&[shared_ref.clone()], &[codex.clone(), openclaw.clone()]).unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    let codex_copy = env.deploy_target("multi-tool", &codex);
    let claw_copy = env.deploy_target("multi-tool", &openclaw);
    assert!(codex_copy.join("SKILL.md").is_file());
    assert!(claw_copy.join("SKILL.md").is_file());

    // 修改库内容后 `deploy sync` 两域均刷新。
    env.skill("shared", Some("通用"), "multi-tool", "---\nname: multi-tool\n---\n# v2\n");
    let sync = env.service().sync(Some(&shared_ref), None, false).unwrap();
    assert!(sync.failures.is_empty(), "{:?}", sync.failures);
    assert!(std::fs::read_to_string(codex_copy.join("SKILL.md")).unwrap().contains("# v2"));
    assert!(std::fs::read_to_string(claw_copy.join("SKILL.md")).unwrap().contains("# v2"));

    // 归档卸载两域副本并移入 `archive/shared/`。
    let archived = env.service().archive_skills(&[shared_ref.clone()]).unwrap();
    assert_eq!(archived.archived, vec!["shared/multi-tool"]);
    assert_eq!(archived.cleanup.len(), 2);
    assert!(!codex_copy.exists());
    assert!(!claw_copy.exists());
    assert!(env.vault.join("archive/shared/通用/multi-tool/SKILL.md").is_file());
    assert_eq!(list_archived(&env.vault, None).unwrap().len(), 1);

    // 若外部出现同名到 code，则从 archive/shared 还原应被唯一性检查拒绝。
    env.skill("code", None, "multi-tool", "# conflicting code\n");
    let blocked_restore = env.service().restore_archived(&[shared_ref.clone()]).unwrap();
    assert_eq!(blocked_restore.restored.len(), 0);
    assert_eq!(blocked_restore.failures.len(), 1);

    // 删除冲突项后再还原成功，最后删除共享技能。
    env.service()
        .delete_skills(&[SkillRef { domain: Domain::Code, name: "multi-tool".into() }])
        .unwrap();
    let ok_restore = env.service().restore_archived(&[shared_ref.clone()]).unwrap();
    assert_eq!(ok_restore.restored, vec!["shared/multi-tool"]);
    assert!(env.vault.join("shared/通用/multi-tool/SKILL.md").is_file());

    env.service().deploy_to(&[shared_ref.clone()], &[codex, openclaw]).unwrap();
    let deleted = env.service().delete_skills(&[shared_ref]).unwrap();
    assert_eq!(deleted.deleted, vec!["shared/multi-tool"]);
    assert!(!env.vault.join("shared/通用/multi-tool").exists());
    assert!(!codex_copy.exists());
    assert!(!claw_copy.exists());
}

#[test]
fn unshare_cleans_dropped_domain_and_aborts_atomically_on_local_edit() {
    let env = Env::new();
    env.skill("shared", Some("工具"), "split-me", "---\nname: split-me\n---\n# split\n");
    let shared_ref = SkillRef { domain: Domain::Shared, name: "split-me".into() };
    let codex = Target::Agent { key: "codex".into() };
    let openclaw = Target::Agent { key: "openclaw".into() };

    env.service().deploy_to(&[shared_ref.clone()], &[codex.clone(), openclaw.clone()]).unwrap();
    env.state.set_hermes_enable("drawing", Domain::Shared, "split-me").unwrap();

    // 在龙虾副本制造本地变更 -> 取消共享到 code 必须整笔中止、不移动目录也不删除代码副本。
    let claw_copy = env.deploy_target("split-me", &openclaw);
    std::fs::write(claw_copy.join("SKILL.md"), "# local dirty edit\n").unwrap();
    assert!(env.service().unshare_skill(&shared_ref, Domain::Code).is_err());
    assert!(env.vault.join("shared/工具/split-me").is_dir());
    assert!(!env.vault.join("code/工具/split-me").exists());
    assert!(env.state.deployment(Domain::Shared, "split-me", "agent:openclaw").unwrap().is_some());
    assert!(env.state.hermes_enabled("drawing", Domain::Shared, "split-me").unwrap());

    // 撤销脏副本（或同步覆盖）后再取消共享到 code -> 成功迁移且清理 openclaw 与 hermes 启用记录。
    env.service().sync(Some(&shared_ref), Some(&openclaw), true).unwrap();
    let outcome = env.service().unshare_skill(&shared_ref, Domain::Code).unwrap();
    assert_eq!(outcome.skill, "code/split-me");
    assert_eq!(outcome.cleanup.len(), 1);
    assert_eq!(outcome.cleanup[0].target, "agent:openclaw");
    assert!(!claw_copy.exists());
    assert!(!env.vault.join("shared/工具/split-me").exists());
    assert!(env.vault.join("code/工具/split-me/SKILL.md").is_file());
    assert!(env.state.deployment(Domain::Code, "split-me", "agent:codex").unwrap().is_some());
    assert!(env.state.deployment(Domain::Shared, "split-me", "agent:codex").unwrap().is_none());
    assert!(env.state.deployment(Domain::Shared, "split-me", "agent:openclaw").unwrap().is_none());
    assert!(!env.state.hermes_enabled("drawing", Domain::Shared, "split-me").unwrap());
}

#[test]
fn presets_and_rename_category_respect_shared_visibility() {
    let env = Env::new();
    env.skill("code", Some("旧类"), "c1", "# c1\n");
    env.skill("shared", Some("旧类"), "s1", "# s1\n");

    // 预设可以加入共享技能；且按库视图分别展示归属。
    let p_code = preset_manage::create(&env.vault, Domain::Code, "开发组", None).unwrap();
    let p_lob = preset_manage::create(&env.vault, Domain::Lobster, "运维组", None).unwrap();
    preset_manage::add_members(&env.vault, Domain::Code, &p_code.id, &["s1".into()]).unwrap();
    preset_manage::add_members(&env.vault, Domain::Lobster, &p_lob.id, &["s1".into()]).unwrap();

    // `preset::manage::list(None)` 只加载 `Domain::LIBRARIES`（不碰 presets/shared.yaml）。
    let all_presets = preset_manage::list(&env.vault, None).unwrap();
    assert_eq!(all_presets.len(), 2);

    let index = SkillIndex::build(&env.vault).unwrap();
    let entry = index.get(&SkillRef { domain: Domain::Shared, name: "s1".into() }).unwrap();
    assert_eq!(entry.to_summary_for(Some(Domain::Code)).presets.len(), 1);
    assert_eq!(entry.to_summary_for(Some(Domain::Code)).presets[0].id, p_code.id);
    assert_eq!(entry.to_summary_for(Some(Domain::Lobster)).presets.len(), 1);
    assert_eq!(entry.to_summary_for(Some(Domain::Lobster)).presets[0].id, p_lob.id);

    // 预设部署在各自库内按 `shared/s1` 解析并部署到本库目标。
    let codex = Target::Agent { key: "codex".into() };
    let deploy_rep = env.service().deploy_preset(Domain::Code, &p_code.id, &[codex.clone()]).unwrap();
    assert!(deploy_rep.failures.is_empty(), "{:?}", deploy_rep.failures);
    assert!(env.deploy_target("s1", &codex).join("SKILL.md").is_file());

    // 重命名分类同时迁移 `code/旧类` 与 `shared/旧类`。
    let renamed = manage::rename_category(&env.vault, Domain::Code, "旧类", "新类").unwrap();
    assert_eq!(renamed, 2);
    assert!(env.vault.join("code/新类/c1/SKILL.md").is_file());
    assert!(env.vault.join("shared/新类/s1/SKILL.md").is_file());
    assert!(!env.vault.join("shared/旧类").exists());
}
