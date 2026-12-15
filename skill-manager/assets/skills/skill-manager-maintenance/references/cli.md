# Skill Manager CLI 参考（外部 Agent 维护与诊断版）

本文件列出配套维护 Skill（`skill-manager-maintenance`）使用的 `skill-manager` CLI（命令行接口）约定，与当前实现保持一致。

> **外部 Agent 权限边界（重要）**：
> - 按照 [SKILL.md](../SKILL.md) 的规范，**外部 Agent 不得使用写库/删库/部署改写/上传命令**直接修改技能内容或 `SkillManagerVault`；所有需要修改技能的需求必须定位清楚后向 `SkillManagerVault` GitHub 仓库提交完整 Issue。
> - 下文明确标注了**【只读诊断与同步】**（外部 Agent 可执行）与**【写入类命令参考】**（仅作库结构说明与诊断对照，供写入 Issue 建议或由桌面内置 Agent／仓库维护者在适用的流程中使用，外部 Agent 禁止直接调用来改技能）。

---

## 一、定位与调用安装后的 CLI

可执行文件为桌面安装包随附的 `skill-manager`（Windows 为 `skill-manager.exe`），与桌面程序同版本。GUI 无需运行，也不要求 `PATH` 包含应用目录。

**macOS**：在实际安装的 `Skill Manager.app/Contents/MacOS/` 中定位 `skill-manager`（常见于 `/Applications/Skill Manager.app` 或 `~/Applications/Skill Manager.app`）：

```bash
"/Applications/Skill Manager.app/Contents/MacOS/skill-manager" --version
"/Applications/Skill Manager.app/Contents/MacOS/skill-manager" --help
"/Applications/Skill Manager.app/Contents/MacOS/skill-manager" --json settings get vault_path
```

**Windows（PowerShell）**：通过 Skill Manager 快捷方式定位安装目录并调用 `skill-manager.exe`：

```powershell
$skillManagerCli = Join-Path $env:LOCALAPPDATA 'Skill Manager\skill-manager.exe'
& $skillManagerCli --version
& $skillManagerCli --help
& $skillManagerCli --json settings get vault_path
```

找不到桌面端 CLI、或 `settings get vault_path` 为 `null` 时，按实际路径与状态报告，不擅自回退源码构建产物。

---

## 二、全局选项与输出约定

所有子命令支持以下全局选项：

| 选项 | 含义 |
|---|---|
| `--vault <path>` | 指定 SkillManagerVault 根目录；未传时读取本机配置 |
| `--state-dir <path>` | 指定本机 SQLite 状态与日志目录 |
| `--json` | 输出 JSON `{ "result": "success|partial|failed", "data": ..., "errors": [] }` |
| `-h, --help` | 帮助 |
| `-V, --version` | 版本 |

- 退出码：`0` 成功；`1` 失败；`2` 部分完成（注意：clap 参数用法错误也会返回 `2`，需通过 `error:` 前缀与业务的 `未完成：` 前缀区分）。
- `<domain>` = `code|lobster`（`import`/`archive list`/`update-repo`/`rejected` 亦接受 `shared`）；`<ref>` = `<code|lobster|shared>/<name>`（分类名不进入 `<ref>`）；`<target>` = Agent key、`shared`（`~/.agents/skills`）或 `hermes:default`（`~/.hermes/skills`）。

---

## 三、外部 Agent 允许执行的只读诊断与同步命令

以下只读命令用于核对技能身份、读取库内原文/覆盖层、核实本机副本及环境状态，以及从上游同步最新真值：

### 3.1 技能与部署状态只读查询

```text
skill list [--domain <domain>] [--query <text>] [--category <c> | --uncategorized]
           [--tag <t>...] [--preset <id>] [--agent <key>] [--deployed-to <target>] [--no-tag]
skill get <ref>
skill read <ref> [--lang zh|orig]
skill file read <ref> --path <relative-path>
skill overlay list <ref>
skill overlay get <ref> --path <relative-path> [--agent <key>] [--os <os>]
skill translation get <ref>
skill archive list [--domain <domain>]
skill rejected [--repo <url>] [--domain <domain>]
skill skipped
deploy status [--target <target>]
```

- `skill get <ref>` 返回该条目的管理元信息（注释、标签、`agents`/`oses` 限制、分类、上游仓库记录）及当前本机 `deployments[]`（含实际 `target_path`）。
- `skill file read <ref> --path <relative-path>` 可只读读取技能目录内任意脚本、`references/` 或正文的原始内容。
- `skill overlay list` / `overlay get` 用于判断待修改部分属于通用层还是 `.manager/overlays/<os>+<agent>/` 覆盖层（省略 `--agent` / `--os` 即通用 `_`）。
- 受管部署始终以 `SkillManagerVault` 为唯一真值，不存在“本地变更暂停清单”。

### 3.2 本机目标、Hermes 与指令只读查询

```text
agent list
agent detect
agent local-skills <target>
agent read-local <target> <name> [--file <技能内相对路径>]
instruction get global|<key>
hermes profiles
hermes list <profile> [--query <text>] [--category <c> | --uncategorized] [--tag <t>...] [--no-tag]
hermes read <profile> <name> [--file <path>]
```

- 用于对比本机目标目录内容与库内原件，识别是否存在散落未受管副本或 Hermes 具名档案实体拷贝差异。
- 注：部署产物的 `SKILL.md` frontmatter `description` 可能带有 `<注释>｜` 注入前缀，属部署期合成行为，提交 Issue 建议修改时不可把该前缀写进库内原件建议。

### 3.3 工具中心、设置与上游库状态只读查询

```text
tool list [--query <text>] [--category <c>]
          [--status installed|not-installed|updatable|latest|failed|unchecked|no-command|no-guide]
tool get <slug>
settings get [<key>...]
settings diagnostics [--export]
settings capacity
sync status
sync conflicts
sync pull
```

- `sync status` 只读返回当前库 Git 连接、远端与工作区状态，可用它或 `git -C "<vault_path>" remote -v` 动态解析实际 `owner/repo` 与 `HEAD` 提交。
- `sync pull` 仅在需要以**上游仓库最新提交为准**同步本地并刷新受管副本时运行（遇到 Git 同步冲突时暂停并由 `sync conflicts` 展示冲突路径）；**外部 Agent 严禁调用 `sync push`**。
- 若需仅按当前本地 Vault 直接刷新受管副本（无改库、无上传），`deploy sync [--ref <ref>] [--target <target>]` 会直接按 `SkillManagerVault` 唯一真值覆盖受管部署。

---

## 四、写入类 CLI 参考（外部 Agent 禁止直接调用以改技能）

> 以下命令用于说明 `SkillManagerVault` 的变更能力，供外部 Agent 在 Issue 中向维护者提出准确的修改建议时对照，或供内置管理 Agent / 仓库维护者在其授权作用域内执行。**外部 Agent 不得直接运行这些命令改动技能库内容、删改技能或推送仓库。**

- **库内技能与元信息写命令**：`skill set`、`skill tag add|detach|rename|remove`、`skill move`、`skill category rename`、`skill file write|remove`、`skill translation set|remove`、`skill overlay set|remove`、`skill create`、`skill copy`、`skill share`、`skill unshare`、`skill delete`、`skill archive add|restore|delete`、`skill adopt`、`skill adopt-hermes`
- **上游跟踪与同步写入命令**：`skill check`、`skill import`、`skill update`、`skill update-repo`、`skill reject-new`、`skill skip|unskip`、`sync push`
- **本机配置 / 部署写命令**：`deploy to`、`deploy preset`、`deploy undo`、`deploy undo-preset`、`agent enable|disable|reorder|set-dir|reset-dir|delete-local`、`instruction set`、`hermes enable|disable`、`tool check|register|set|set-install|skill-link`、`settings set-auto-check|set-git-auto-push`
- 语义备注（便于撰写准确的 Issue 建议）：
  - 受管部署不再保留“外改暂停”，`deploy to` / `deploy sync` / `deploy undo` / `skill delete` / `skill archive add` / `skill unshare` 会直接以库内为准覆盖或清理对应受管副本。
  - 兼容参数 `--overwrite-local`、`--discard-local-changes`、`deploy status --paused` 已废弃且从主帮助隐藏，不再推荐在新说明或 Issue 建议中使用。
