//! FR-058：真实来源预览、显式入库与后续新增共用隐藏目录边界。
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use skill_manager_core::deploy::targets::{AgentCatalog, TargetResolver};
use skill_manager_core::domain::Domain;
use skill_manager_core::state::StateStore;
use skill_manager_core::upstream::{CheckScope, UpstreamService};
use skill_manager_core::vault::acquire::CategoryChoice;

fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn commit(root: &Path) {
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-m",
            "fixture",
        ],
    );
}

#[test]
fn hidden_candidates_cannot_be_previewed_imported_or_reported_as_additions() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&vault).unwrap();
    git(&source, &["init", "--initial-branch=main"]);
    write(
        &source,
        "visible/SKILL.md",
        "---\ndescription: visible\n---\nOriginal\n",
    );
    write(
        &source,
        "visible/.manager/meta.yaml",
        "comment: 保留管理资料\n",
    );
    write(&source, "visible/.config/settings.json", "{}\n");
    for path in [
        ".cursor/skills/hidden",
        ".agent/skills/hidden",
        "nested/.custom/hidden",
    ] {
        write(&source, &format!("{path}/SKILL.md"), "Hidden\n");
    }
    commit(&source);

    let state = StateStore::open(&temp.path().join("state")).unwrap();
    let resolver = TargetResolver::new(&temp.path().join("home"), AgentCatalog::embedded());
    let service = UpstreamService::new(vault.clone(), &state, &resolver);
    let repo = source.to_string_lossy().into_owned();
    let cancel = AtomicBool::new(false);
    let preview = service.preview(&repo, None, &mut |_| {}, &cancel).unwrap();
    assert_eq!(preview.skill_count, 1);
    assert_eq!(preview.default_category, None);
    assert_eq!(preview.candidates[0].subpath, "visible");

    let imported = service
        .import(
            &repo,
            None,
            Domain::Code,
            &[
                "visible".to_string(),
                ".cursor/skills/hidden".to_string(),
                ".agent/skills/hidden".to_string(),
            ],
            CategoryChoice::Default,
            &mut |_| {},
            &cancel,
        )
        .unwrap();
    assert_eq!(imported.items.len(), 1);
    assert_eq!(imported.errors.len(), 2);
    assert!(!vault.join("code/hidden").exists());
    let metadata = skill_manager_core::manager::MetaFile::load(&vault.join("code/visible"))
        .unwrap()
        .meta()
        .unwrap();
    assert_eq!(metadata.comment.as_deref(), Some("保留管理资料"));
    assert!(vault.join("code/visible/.config/settings.json").is_file());

    write(
        &source,
        "nested/.cursor/skills/new-hidden/SKILL.md",
        "Hidden addition\n",
    );
    write(
        &source,
        ".agents/skills/new-hidden/SKILL.md",
        "Hidden addition\n",
    );
    write(&source, "public.name/SKILL.md", "Visible addition\n");
    commit(&source);
    let report = service
        .check(&CheckScope::All, &mut |_| {}, &cancel)
        .unwrap();
    assert!(report.repos.iter().all(|r| r.error.is_none()), "{report:?}");
    let additions: Vec<_> = report
        .candidates
        .iter()
        .filter(|c| c.is_new)
        .map(|c| c.subpath.as_str())
        .collect();
    assert_eq!(additions, vec!["public.name"]);
}

#[test]
fn application_assets_offer_only_the_two_external_skills() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let candidates = skill_manager_core::upstream::discover::scan_repo(&assets).unwrap();
    let names: Vec<_> = candidates.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["skill-manager-hermes", "skill-manager-maintenance"]
    );
}
