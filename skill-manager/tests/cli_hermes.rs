//! US6：通过 Hermes 档案使用龙虾技能（T057）。
//!
//! 夹具按 research.md §五 对**当前真实 Hermes 安装**的只读核实结论构造：
//! 根 = `<临时 home>/.hermes`（default 技能目录 `<root>/skills`），具名档案 =
//! `<root>/profiles/<名>`（含身份标记 `config.yaml`），墓碑在 `profiles/.deleted/<名>`。
//! 全程只在临时目录内读写；不触碰真实 `~/.hermes`。
//!
//! 场景：明确启用、不自动扩散、内容更新保持选择、支持收窄保留已有启用且阻止新增、
//! 档案独有技能收编至龙虾库和 default、批量启停。

mod common;

use common::TestEnv;
use serde_json::Value;

fn names(items: &Value) -> Vec<String> {
    items
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn find_item<'a>(items: &'a Value, name: &str) -> Option<&'a Value> {
    items
        .as_array()?
        .iter()
        .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
}

fn profile_item<'a>(skills: &'a Value, name: &str) -> &'a Value {
    find_item(skills, name).unwrap_or_else(|| panic!("档案技能列表缺少 {name}：{skills}"))
}

/// 在临时 HOME 内搭好假 Hermes 根与两个具名档案。
fn hermes_env() -> TestEnv {
    let env = TestEnv::new();
    env.hermes_init();
    env.hermes_profile("blank");
    env.hermes_profile("drawing");
    env
}

#[test]
fn read_profile_local_skill_does_not_adopt_or_change_enable_state() {
    let env = hermes_env();
    let dir = env.hermes_profile_skill("blank", "local-only", "# 档案独有正文\n");
    std::fs::create_dir_all(dir.join("references")).unwrap();
    std::fs::write(dir.join("references/guide.md"), "独有文件").unwrap();
    let before = env.cli_json(&["hermes", "list", "blank"]);
    let body = env.cli_json(&["hermes", "read", "blank", "local-only"]);
    assert_eq!(body["text"], "# 档案独有正文\n");
    let file = env.cli_json(&[
        "hermes",
        "read",
        "blank",
        "local-only",
        "--file",
        "references/guide.md",
    ]);
    assert_eq!(file["text"], "独有文件");
    assert_ne!(
        env.cli_json_raw(&[
            "hermes",
            "read",
            "blank",
            "local-only",
            "--file",
            "../../config.yaml"
        ])
        .0,
        0
    );
    assert!(!env.path("lobster/local-only").exists());
    assert!(!env.hermes_root().join("skills/local-only").exists());
    assert_eq!(env.cli_json(&["hermes", "list", "blank"]), before);
}

#[test]
fn profiles_lists_default_and_identity_profiles_only() {
    let env = hermes_env();
    // 无身份标记的副作用目录与已删除（有墓碑）的目录都不应被认作档案。
    env.hermes_stray_dir("sideeffect");
    let env2 = hermes_env();
    env2.hermes_profile("gone");
    env2.hermes_tombstone("gone");

    let data = env.cli_json(&["hermes", "profiles"]);
    let listed = names(&data["profiles"]);
    assert!(listed.contains(&"default".to_string()), "{listed:?}");
    assert!(listed.contains(&"blank".to_string()), "{listed:?}");
    assert!(listed.contains(&"drawing".to_string()), "{listed:?}");
    assert!(!listed.contains(&"sideeffect".to_string()), "{listed:?}");
    assert!(
        data["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == "default" && item["kind"] == "default"),
        "{data}"
    );

    let data2 = env2.cli_json(&["hermes", "profiles"]);
    let listed2 = names(&data2["profiles"]);
    assert!(!listed2.contains(&"gone".to_string()), "{listed2:?}");
}

#[test]
fn catalog_precedes_local_without_default_and_toggles_are_independent() {
    let env = hermes_env();
    env.write_skill("lobster", Some("绘画"), "zulu", "# v1\n");
    env.write_skill("shared", None, "middle", "# shared\n");
    env.write_skill("code", None, "code-only", "# code\n");
    env.hermes_profile_skill("blank", "aaa", "# private\n");
    env.commit_all("技能目录");

    let list = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(names(&list["skills"]), ["middle", "zulu", "aaa"]);
    let zulu = profile_item(&list["skills"], "zulu");
    assert_eq!(zulu["enabled"], false);
    assert_eq!(zulu["in_default_pool"], false);
    assert_eq!(zulu["category"], "绘画");
    assert!(zulu.get("path").is_none());
    assert_eq!(list["skills"][0]["library_skill"], "shared/middle");
    assert_eq!(list["skills"][2]["needs_adoption"], true);
    let copy = env.hermes_root().join("profiles/blank/skills/zulu");
    assert!(!copy.exists());
    env.cli_json(&["hermes", "enable", "blank", "zulu", "middle"]);
    assert!(copy.join("SKILL.md").is_file() && !TestEnv::is_symlink(&copy));
    assert!(!env.hermes_root().join("skills/zulu").exists());
    assert!(!env.hermes_root().join("profiles/drawing/skills/zulu").exists());
    std::fs::write(copy.join(".usage.json"), "lock").unwrap();
    env.write_skill("lobster", Some("绘画"), "zulu", "# v2\n");
    env.cli_json(&["deploy", "sync", "--ref", "lobster/zulu"]);
    assert_eq!(std::fs::read_to_string(copy.join("SKILL.md")).unwrap(), "# v2\n");
    assert_eq!(std::fs::read_to_string(copy.join(".usage.json")).unwrap(), "lock");
    assert!(!env.hermes_root().join("skills/zulu").exists());
    env.cli_json(&["hermes", "enable", "default", "zulu"]);
    assert!(env.hermes_root().join("skills/zulu/SKILL.md").is_file());
    env.cli_json(&["hermes", "disable", "default", "zulu"]);
    assert!(!env.hermes_root().join("skills/zulu").exists());
    assert!(copy.exists());
    env.cli_json(&["hermes", "disable", "blank", "zulu"]);
    env.cli_json(&["deploy", "sync"]);
    assert!(!copy.exists());
    let after = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(profile_item(&after["skills"], "zulu")["enabled"], false);
    env.cli_json(&["skill", "archive", "add", "shared/middle"]);
    assert!(!env.hermes_root().join("profiles/blank/skills/middle").exists());
    assert!(env.hermes_root().join("profiles/blank/skills/aaa/SKILL.md").is_file());
}

#[test]
fn local_conflicts_and_config_blocks_never_install_or_remove_content() {
    let env = hermes_env();
    env.write_skill("lobster", None, "alpha", "# managed\n");
    env.hermes_profile_skill("blank", "alpha", "# private\n");
    env.hermes_profile_with_disabled("drawing", Some(&["alpha"]));
    env.commit_all("同名技能");
    for action in ["enable", "disable"] {
        assert_ne!(env.cli_json_raw(&["hermes", action, "blank", "alpha"]).0, 0);
    }
    assert_eq!(env.hermes_read("profiles/blank/skills/alpha/SKILL.md").as_deref(), Some("# private\n"));
    assert_ne!(env.cli_json_raw(&["hermes", "enable", "drawing", "alpha"]).0, 0);
    assert!(!env.hermes_root().join("profiles/drawing/skills/alpha").exists());
    assert!(!env.hermes_root().join("skills/alpha").exists());
}

#[test]
fn enable_is_explicit_and_does_not_spread() {
    let env = hermes_env();
    env.write_skill("lobster", None, "alpha", "# alpha\n");
    env.write_skill("lobster", None, "beta", "# beta\n");
    env.commit_all("加入龙虾技能");
    env.cli_json(&["deploy", "to", "hermes:default", "lobster/alpha"]);
    env.cli_json(&["deploy", "to", "hermes:default", "lobster/beta"]);

    // 明确为 blank 启用 alpha。
    let result = env.cli_json(&["hermes", "enable", "blank", "alpha"]);
    assert_eq!(result["items"][0]["ok"], true, "{result}");

    let copy = env.hermes_root().join("profiles/blank/skills/alpha");
    assert!(
        copy.is_dir() && !TestEnv::is_symlink(&copy),
        "具名档案启用应为独立实体拷贝：{copy:?}"
    );
    assert!(copy.join("SKILL.md").is_file(), "拷贝应含技能入口");
    let default_text =
        std::fs::read_to_string(env.hermes_root().join("skills/alpha/SKILL.md")).unwrap();
    let profile_text = std::fs::read_to_string(copy.join("SKILL.md")).unwrap();
    assert_eq!(profile_text, default_text, "档案和 default 应使用相同的库内合成结果");

    // beta 已部署到 default，但未对 blank 启用：不自动扩散。
    assert!(
        !env.hermes_root()
            .join("profiles/blank/skills/beta")
            .exists(),
        "新部署到 default 的技能不应自动出现在其他档案"
    );

    let list = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(
        profile_item(&list["skills"], "alpha")["enabled"],
        true,
        "{list}"
    );
    assert_eq!(
        profile_item(&list["skills"], "beta")["enabled"],
        false,
        "{list}"
    );
}

#[test]
fn hermes_agent_deploy_is_recognized_as_a_default_install() {
    let env = hermes_env();
    env.write_skill("lobster", Some("AI绘画"), "painter", "# painter\n");
    env.commit_all("加入龙虾技能");
    // 龙虾库安装进 Hermes（记录为 agent:hermes）。各档案都能识别这条默认部署。
    env.cli_json(&["deploy", "to", "hermes", "lobster/painter"]);

    let list = env.cli_json(&["hermes", "list", "blank"]);
    let item = profile_item(&list["skills"], "painter");
    assert_eq!(
        item["in_default_pool"], true,
        "已安装进 Hermes 的技能应出现在每个档案列表：{list}"
    );
    assert_eq!(item["enabled"], false, "看见不等于启用：{list}");
    assert_eq!(item["category"], "AI绘画", "{item}");

    let result = env.cli_json(&["hermes", "enable", "blank", "painter"]);
    assert_eq!(result["items"][0]["ok"], true, "{result}");
    let copy = env.hermes_root().join("profiles/blank/skills/painter");
    assert!(
        copy.is_dir() && !TestEnv::is_symlink(&copy),
        "具名档案启用应为独立实体拷贝：{copy:?}"
    );
}

#[test]
fn content_update_keeps_selection() {
    let env = hermes_env();
    env.write_skill("lobster", None, "alpha", "# alpha v1\n");
    env.commit_all("加入龙虾技能");
    env.cli_json(&["deploy", "to", "hermes:default", "lobster/alpha"]);
    env.cli_json(&["hermes", "enable", "blank", "alpha"]);

    // 库内内容更新并同步：未改动的档案拷贝应跟着刷新，启用选择保持。
    env.write_skill("lobster", None, "alpha", "# alpha v2\n");
    env.commit_all("更新龙虾技能");
    env.cli_json(&["deploy", "sync"]);

    let list = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(
        profile_item(&list["skills"], "alpha")["enabled"],
        true,
        "内容更新不得重置启用选择：{list}"
    );
    assert!(
        env.hermes_read("skills/alpha/SKILL.md")
            .is_some_and(|text| text.contains("v2")),
        "default 副本应更新到同一份新内容"
    );
    let copy = env.hermes_root().join("profiles/blank/skills/alpha");
    assert!(
        copy.is_dir() && !TestEnv::is_symlink(&copy),
        "启用拷贝应保持为实体目录：{copy:?}"
    );
    let profile_text = std::fs::read_to_string(copy.join("SKILL.md")).unwrap();
    assert!(
        profile_text.contains("v2"),
        "未改动的档案拷贝应同步到新内容：{profile_text}"
    );
}

#[test]
fn support_narrowing_keeps_existing_enable_and_blocks_new() {
    let env = hermes_env();
    env.write_skill("lobster", None, "gamma", "# gamma\n");
    env.commit_all("加入龙虾技能");
    env.cli_json(&["deploy", "to", "hermes:default", "lobster/gamma"]);
    env.cli_json(&["hermes", "enable", "blank", "gamma"]);

    // 收窄支持范围：不再声明支持 hermes。
    env.cli_json(&["skill", "set", "lobster/gamma", "--agents", "codex"]);

    // 已有启用保留并警告。
    let list = env.cli_json(&["hermes", "list", "blank"]);
    let item = profile_item(&list["skills"], "gamma");
    assert_eq!(item["enabled"], true, "已有启用应保留：{list}");
    assert!(
        item["warning"]
            .as_str()
            .is_some_and(|text| text.contains("支持")),
        "应给出支持收窄警告：{item}"
    );

    // 新增到另一档案被阻止。
    let (code, result) = env.cli_json_raw(&["hermes", "enable", "drawing", "gamma"]);
    assert_ne!(code, 0, "不支持的目标不得新增启用：{result}");
    assert_eq!(result["result"], "failed", "{result}");
    assert!(
        result["errors"]
            .as_array()
            .is_some_and(|errors| errors.iter().any(|error| error["message"]
                .as_str()
                .is_some_and(|text| text.contains("禁止新增启用")))),
        "应报告禁止新增启用：{result}"
    );
    assert!(
        !env.hermes_root()
            .join("profiles/drawing/skills/gamma")
            .exists()
    );
}

#[test]
fn adopt_profile_skill_into_lobster_and_default() {
    let env = hermes_env();
    env.hermes_profile_skill("blank", "mydog", "# mydog\n");

    let result = env.cli_json(&["skill", "adopt-hermes", "blank", "mydog"]);
    assert_eq!(result["items"][0]["ok"], true, "{result}");

    // 进入龙虾库并部署到 default。
    assert!(
        env.vault.join("lobster/mydog/SKILL.md").exists(),
        "应收编进龙虾库"
    );
    let list = env.cli_json(&["hermes", "list", "default"]);
    assert_eq!(
        profile_item(&list["skills"], "mydog")["enabled"],
        true,
        "{list}"
    );

    // 原档案启用状态保持（仍可用）。
    let blank = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(
        profile_item(&blank["skills"], "mydog")["enabled"],
        true,
        "{blank}"
    );

    // 同名阻止：再次收编失败。
    let (code, again) = env.cli_json_raw(&["skill", "adopt-hermes", "blank", "mydog"]);
    assert_ne!(code, 0, "同域同名应阻止：{again}");
}

#[test]
fn batch_enable_disable() {
    let env = hermes_env();
    for name in ["a", "b", "c"] {
        env.write_skill("lobster", None, name, &format!("# {name}\n"));
    }
    env.commit_all("加入龙虾技能");
    let enabled = env.cli_json(&["hermes", "enable", "blank", "a", "b"]);
    assert_eq!(enabled["items"].as_array().unwrap().len(), 2, "{enabled}");
    let list = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(profile_item(&list["skills"], "a")["enabled"], true);
    assert_eq!(profile_item(&list["skills"], "b")["enabled"], true);
    assert_eq!(profile_item(&list["skills"], "c")["enabled"], false);

    let disabled = env.cli_json(&["hermes", "disable", "blank", "a", "b"]);
    assert_eq!(disabled["items"].as_array().unwrap().len(), 2, "{disabled}");
    let list = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(profile_item(&list["skills"], "a")["enabled"], false);
    assert_eq!(profile_item(&list["skills"], "b")["enabled"], false);
    assert!(
        !env.hermes_root().join("profiles/blank/skills/a").exists(),
        "禁用应移除档案内的启用拷贝"
    );
}

#[test]
fn identity_commands_are_withdrawn_and_do_not_write_soul() {
    let env = hermes_env();
    std::fs::write(env.hermes_root().join("SOUL.md"), "旧 default").unwrap();
    std::fs::write(env.hermes_root().join("profiles/blank/SOUL.md"), "旧 blank").unwrap();

    let (set_code, set_out) = env.cli_json_raw(&["hermes", "identity", "set", "global", "--stdin"]);
    let set_stdin = env.cli_with_stdin(
        &["--json", "hermes", "identity", "set", "global", "--stdin"],
        "全局人格",
    );
    assert_ne!(set_stdin.status.code().unwrap_or(-1), 0);
    let set_text = format!(
        "{}{}",
        String::from_utf8_lossy(&set_stdin.stdout),
        String::from_utf8_lossy(&set_stdin.stderr)
    );
    assert!(
        set_text.contains("Hermes 自身管理") || set_out.to_string().contains("Hermes 自身管理"),
        "set_code={set_code} set_out={set_out} stdin={set_text}"
    );

    let (get_code, get_out) = env.cli_json_raw(&["hermes", "identity", "get", "global"]);
    assert_ne!(get_code, 0, "{get_out}");
    assert!(get_out.to_string().contains("Hermes 自身管理"), "{get_out}");

    let (dist_code, dist_out) = env.cli_json_raw(&["hermes", "identity", "distribute"]);
    assert_ne!(dist_code, 0, "{dist_out}");
    assert!(
        dist_out.to_string().contains("Hermes 自身管理"),
        "{dist_out}"
    );

    assert_eq!(env.hermes_read("SOUL.md").as_deref(), Some("旧 default"));
    assert_eq!(
        env.hermes_read("profiles/blank/SOUL.md").as_deref(),
        Some("旧 blank")
    );
}

#[test]
fn preset_installs_and_uninstalls_only_in_selected_profile() {
    let env = hermes_env();
    env.write_skill("lobster", None, "a", "# a\n");
    env.write_skill("lobster", None, "b", "# b\n");
    env.write_skill("lobster", None, "c", "# c\n");
    env.commit_all("加入龙虾技能");

    // 预先只把 a 部署进 default；b 尚未安装到 Hermes。
    env.cli_json(&["deploy", "to", "hermes:default", "lobster/a"]);
    env.cli_json(&["preset", "create", "lobster", "ops"]);
    env.cli_json(&["preset", "members", "lobster", "ops", "--add", "a,b"]);

    // default 档案禁止通过预设启停。
    let (default_code, _) = env.cli_json_raw(&["hermes", "enable-preset", "default", "ops"]);
    assert_ne!(default_code, 0);

    // 在 blank 档案一键启用预设：只为 blank 安装 a、b，不影响 drawing。
    let enabled = env.cli_json(&["hermes", "enable-preset", "blank", "ops"]);
    assert_eq!(enabled["installed"], 2, "{enabled}");
    assert_eq!(enabled["changed"], 2, "{enabled}");
    assert!(!env.hermes_root().join("skills/b").exists());

    let blank_list = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(profile_item(&blank_list["skills"], "a")["enabled"], true);
    assert_eq!(profile_item(&blank_list["skills"], "b")["enabled"], true);

    let drawing_list = env.cli_json(&["hermes", "list", "drawing"]);
    assert_eq!(profile_item(&drawing_list["skills"], "a")["enabled"], false);
    assert_eq!(profile_item(&drawing_list["skills"], "b")["enabled"], false);

    // 也在 drawing 启用 a，验证后续在 blank 禁用预设不影响 drawing 与 default。
    env.cli_json(&["hermes", "enable", "drawing", "a"]);

    let disabled = env.cli_json(&["hermes", "disable-preset", "blank", "ops"]);
    assert_eq!(disabled["changed"], 2, "{disabled}");

    let blank_after = env.cli_json(&["hermes", "list", "blank"]);
    assert_eq!(profile_item(&blank_after["skills"], "a")["enabled"], false);
    assert_eq!(profile_item(&blank_after["skills"], "b")["enabled"], false);
    assert!(!env.hermes_root().join("profiles/blank/skills/a").exists());

    // default 与 drawing 均不受影响。
    assert!(env.hermes_root().join("skills/a/SKILL.md").is_file());
    assert!(!env.hermes_root().join("skills/b").exists());
    let drawing_after = env.cli_json(&["hermes", "list", "drawing"]);
    assert_eq!(profile_item(&drawing_after["skills"], "a")["enabled"], true);
}

#[test]
fn named_profile_copy_is_independent_and_preserves_lock_sidecar() {
    let env = hermes_env();
    env.write_skill("lobster", None, "alpha", "# alpha v1\n");
    env.commit_all("加入龙虾技能");
    env.cli_json(&["deploy", "to", "hermes:default", "lobster/alpha"]);
    env.cli_json(&["hermes", "enable", "blank", "alpha"]);

    let profile = env.hermes_root().join("profiles/blank/skills/alpha");
    let default = env.hermes_root().join("skills/alpha");
    std::fs::write(profile.join(".usage.json"), "{\"locked\":true}\n").unwrap();
    std::fs::write(profile.join("SKILL.md"), "# alpha profile-edit\n").unwrap();

    env.write_skill("lobster", None, "alpha", "# alpha v2\n");
    env.commit_all("更新龙虾技能");
    let synced = env.cli_json(&["deploy", "sync"]);
    assert!(synced["items"].as_array().is_some_and(|items| !items.is_empty()));
    let after = std::fs::read_to_string(profile.join("SKILL.md")).unwrap();
    assert!(
        after.contains("v2"),
        "deploy sync 应按库唯一真值直接刷新档案拷贝：{after}"
    );
    assert!(
        env.hermes_read("skills/alpha/SKILL.md")
            .is_some_and(|text| text.contains("v2")),
        "default 池应已更新"
    );
    assert!(
        !std::fs::read_to_string(default.join("SKILL.md"))
            .unwrap()
            .contains("profile-edit")
    );
    assert_eq!(
        std::fs::read_to_string(profile.join(".usage.json")).unwrap(),
        "{\"locked\":true}\n",
        "覆盖内容时应保留 curator lock 旁路文件"
    );

    // 隐藏的兼容参数 `--overwrite-local` 仍可正常解析运行。
    let (compat_code, _) = env.cli_json_raw(&[
        "deploy",
        "sync",
        "--ref",
        "lobster/alpha",
        "--target",
        "hermes:default",
        "--overwrite-local",
    ]);
    assert_eq!(compat_code, 0);

    env.cli_json(&["hermes", "disable", "blank", "alpha"]);
    assert!(!profile.exists(), "禁用只删档案拷贝");
    assert!(default.join("SKILL.md").is_file(), "禁用不得动 default 池");
}
