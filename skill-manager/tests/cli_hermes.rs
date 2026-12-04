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
    assert_eq!(profile_text, default_text, "启用时应从 default 复制内容");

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
fn hermes_agent_deploy_is_default_pool_for_other_profiles() {
    let env = hermes_env();
    env.write_skill("lobster", Some("AI绘画"), "painter", "# painter\n");
    env.commit_all("加入龙虾技能");
    // 龙虾库安装进 Hermes（记录为 agent:hermes）。各档案列表共用这份候选池。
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
    env.cli_json(&[
        "deploy",
        "to",
        "hermes:default",
        "lobster/a",
        "lobster/b",
        "lobster/c",
    ]);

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
fn preset_enable_auto_installs_missing_to_default_and_disable_only_affects_profile() {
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

    // 在 blank 档案一键启用预设：自动把 b 装进 default，且只为 blank 启用 a、b，不影响 drawing。
    let enabled = env.cli_json(&["hermes", "enable-preset", "blank", "ops"]);
    assert_eq!(enabled["installed"], 1, "{enabled}");
    assert_eq!(enabled["changed"], 2, "{enabled}");
    assert!(env.hermes_root().join("skills/b/SKILL.md").is_file());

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
    assert!(env.hermes_root().join("skills/b/SKILL.md").is_file());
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
    let message = synced["items"][0]["message"].as_str().unwrap_or("");
    assert!(
        message.contains("blank") && message.contains("未覆盖"),
        "档案内已改动的拷贝应跳过覆盖：{synced}"
    );
    assert_eq!(
        std::fs::read_to_string(profile.join("SKILL.md")).unwrap(),
        "# alpha profile-edit\n"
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

    env.cli_json(&[
        "deploy",
        "sync",
        "--ref",
        "lobster/alpha",
        "--target",
        "hermes:default",
        "--overwrite-local",
    ]);
    let after = std::fs::read_to_string(profile.join("SKILL.md")).unwrap();
    assert!(
        after.contains("v2"),
        "overwrite-local 应覆盖档案拷贝：{after}"
    );
    assert_eq!(
        std::fs::read_to_string(profile.join(".usage.json")).unwrap(),
        "{\"locked\":true}\n",
        "覆盖内容时应保留 curator lock 旁路文件"
    );

    env.cli_json(&["hermes", "disable", "blank", "alpha"]);
    assert!(!profile.exists(), "禁用只删档案拷贝");
    assert!(default.join("SKILL.md").is_file(), "禁用不得动 default 池");
}

fn usage_locked(skills_dir: &std::path::Path, name: &str) -> bool {
    let text = std::fs::read_to_string(skills_dir.join(".usage.json")).unwrap_or_default();
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    value
        .get(name)
        .and_then(|item| item.get("locked"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

#[test]
fn save_unpromoted_skill_writes_profile_disk_not_vault() {
    let env = hermes_env();
    env.hermes_profile_skill("blank", "local-only", "# 档案独有正文\n");
    let src = env.root.path().join("body.md");
    std::fs::write(&src, "# saved-v2\n").unwrap();
    env.cli_json(&[
        "hermes",
        "save",
        "blank",
        "local-only",
        "--from",
        src.to_str().unwrap(),
    ]);
    assert_eq!(
        std::fs::read_to_string(
            env.hermes_root()
                .join("profiles/blank/skills/local-only/SKILL.md")
        )
        .unwrap(),
        "# saved-v2\n"
    );
    assert!(
        !env.vault.join("lobster/local-only").exists(),
        "未升格保存不得写入龙虾库"
    );
}

#[test]
fn disable_unpromoted_deletes_only_copy_without_vault() {
    let env = hermes_env();
    env.hermes_profile_skill("blank", "local-only", "# 档案独有正文\n");
    env.cli_json(&["hermes", "disable", "blank", "local-only"]);
    assert!(
        !env.hermes_root()
            .join("profiles/blank/skills/local-only")
            .exists(),
        "禁用应删除该档案唯一副本"
    );
    assert!(
        !env.vault.join("lobster/local-only").exists(),
        "禁用未升格技能不得写入龙虾库"
    );
}

#[test]
fn adopt_and_deploy_lock_profile_usage_json() {
    let env = hermes_env();
    env.hermes_profile_skill("blank", "mydog", "# mydog\n");
    env.cli_json(&["skill", "adopt-hermes", "blank", "mydog"]);
    assert!(
        usage_locked(&env.hermes_root().join("profiles/blank/skills"), "mydog"),
        "升格后该档案应锁定"
    );
    assert!(
        usage_locked(&env.hermes_root().join("skills"), "mydog"),
        "升格部署到 default 后 default 也应锁定"
    );

    env.write_skill("lobster", None, "alpha", "# alpha\n");
    env.commit_all("加入龙虾技能");
    env.cli_json(&["deploy", "to", "hermes:default", "lobster/alpha"]);
    env.cli_json(&["hermes", "enable", "drawing", "alpha"]);
    assert!(
        usage_locked(&env.hermes_root().join("profiles/drawing/skills"), "alpha"),
        "启用到另一档案应锁定"
    );
    assert!(
        usage_locked(&env.hermes_root().join("skills"), "alpha"),
        "部署到 default 应锁定"
    );
}

#[test]
fn save_promoted_skill_is_live_on_unpaused_copies() {
    let env = hermes_env();
    env.write_skill("lobster", None, "alpha", "# alpha v1\n");
    env.commit_all("加入龙虾技能");
    env.cli_json(&["deploy", "to", "hermes:default", "lobster/alpha"]);
    env.cli_json(&["hermes", "enable", "blank", "alpha"]);
    let src = env.root.path().join("alpha-v2.md");
    std::fs::write(&src, "# alpha v2\n").unwrap();
    env.cli_json(&[
        "hermes",
        "save",
        "blank",
        "alpha",
        "--from",
        src.to_str().unwrap(),
    ]);
    let vault = std::fs::read_to_string(env.vault.join("lobster/alpha/SKILL.md")).unwrap();
    assert!(vault.contains("v2"), "已升格保存应写入龙虾库：{vault}");
    assert!(
        env.hermes_read("skills/alpha/SKILL.md")
            .is_some_and(|text| text.contains("v2")),
        "default 未暂停副本应立刻是新内容"
    );
    let copy = std::fs::read_to_string(
        env.hermes_root()
            .join("profiles/blank/skills/alpha/SKILL.md"),
    )
    .unwrap();
    assert!(
        copy.contains("v2"),
        "具名档案未暂停副本应立刻是新内容：{copy}"
    );
}

#[test]
fn adopt_default_unpromoted_skill() {
    let env = hermes_env();
    let dir = env.hermes_root().join("skills/solo");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), "# solo\n").unwrap();
    let result = env.cli_json(&["skill", "adopt-hermes", "default", "solo"]);
    assert_eq!(result["items"][0]["ok"], true, "{result}");
    assert!(
        env.vault.join("lobster/solo/SKILL.md").exists(),
        "default 未升格技能应能升格进龙虾库"
    );
    assert!(
        dir.join("SKILL.md").is_file(),
        "升格不得删掉 default 上的原目录"
    );
    assert!(usage_locked(&env.hermes_root().join("skills"), "solo"));
}
