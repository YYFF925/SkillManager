---
name: skill-manager-maintenance
description: 外部 Agent 维护与反馈 SkillManagerVault 技能的只读规范：禁止在本地直接修改技能库或受管副本，也禁止推送同步；统一通过只读诊断定位问题，并向 SkillManagerVault 的 GitHub 仓库提交包含问题现象、当前环境与使用场景、根因定位和建议修改位置的完整 Issue。
---

# Skill Manager 维护与 Issue 提报规范（外部 Agent 只读模式）

本 Skill 用于外部编码 Agent 与龙虾 Agent 对受 `Skill Manager` 管理的技能进行**问题诊断、规范核查与上游 Issue 提报**。

## 一、核心原则（红线：严禁外部直接修改技能）

**`SkillManagerVault` 上游库始终是所有技能的唯一真值（Single Source of Truth）。**

1. **禁止直接修改任何本机部署副本**：
   不要直接编辑 `~/.agents/skills/<name>`、`~/.hermes/skills/<name>`、各编码 Agent 技能目录或 Hermes 具名档案目录下的受管副本。受管副本会在 `sync pull`、`deploy sync`、`deploy to` 时由库内原件**直接按库覆盖**，不会再暂停或回流。
2. **禁止修改本机 `SkillManagerVault` 或执行写入/推送**：
   外部 Agent 不得在本机修改库内技能文件（`SKILL.md`、`references/`、`scripts/`、`.manager/`）、分类目录、标签或覆盖层，也不得用 `skill set`、`skill create`、`skill delete`、`skill archive`、`skill overlay set`、`skill translation set` 等命令改库，**禁止执行 `sync push`**。
3. **修改需求统一提 GitHub Issue 到 `SkillManagerVault`**：
   当你在使用某项技能时发现问题（如指令有误、命令过时、缺少参数、跨平台兼容问题、路径/脚本缺陷、描述或覆盖层需要补充等），**必须改为向 `SkillManagerVault` 的 GitHub 仓库提交一份内容完整的 Issue**。仓库维护者会定期处理所有 Issue 并更新上游库；各设备只需随后通过 `sync pull`（或桌面端/自动同步）拉取最新上游版本即可。
4. **范围边界**：
   - 本规范约束所有**外部 Agent**（如 Claude Code、Codex、Antigravity、Gemini CLI、OpenCode、Hermes 等）。
   - 如果用户明确在桌面应用内通过**内置管理 Agent**要求就地改库并上传，由桌面端内置 Agent 专属规范与工具链路处理（见 `skill-manager-builtin-agent`），不通过本 Skill 放开外部写库。

---

## 二、定位与调用 `skill-manager` CLI（仅限只读排查与拉取同步）

外部 Agent 仍可调用本机已安装的 `skill-manager` CLI 来读取技能结构、确认部署目标、查看覆写合成关系或同步上游最新状态。GUI 无需运行，也不要求 `PATH` 包含应用目录。

**macOS**：在实际安装的 `Skill Manager.app/Contents/MacOS/` 中定位 `skill-manager`（通常在 `/Applications/Skill Manager.app` 或 `~/Applications/Skill Manager.app`）：

```bash
SKILL_MANAGER_CLI="/Applications/Skill Manager.app/Contents/MacOS/skill-manager"
"$SKILL_MANAGER_CLI" --version
"$SKILL_MANAGER_CLI" --json settings get vault_path
```

**Windows（PowerShell）**：通过桌面快捷方式“目标”定位安装目录，同目录下的 `skill-manager.exe` 即 CLI（标准用户安装位置参考如下）：

```powershell
$skillManagerCli = Join-Path $env:LOCALAPPDATA 'Skill Manager\skill-manager.exe'
& $skillManagerCli --version
& $skillManagerCli --json settings get vault_path
```

约定说明：

- 带 `--json` 参数时输出结构化 JSON：`{ "result": "success|partial|failed", "data": ..., "errors": [] }`。
- 若本机找不到桌面端 CLI、或 `settings get vault_path` 为 `null`，如实检查并记录在本报告中，不擅自回退到源码构建产物。
- 详细 CLI 只读命令列表见 [references/cli.md](references/cli.md)。

---

## 三、动态识别目标 `SkillManagerVault` GitHub 仓库

不要把 GitHub 仓库路径写成固定不变的死值；提交 Issue 前先从本机接入的库配置解析真实仓库（解析不到时以 `YYFF925/SkillManagerVault` 作为默认目标）：

1. 读取本机 Vault 路径与 Git 状态：
   - `skill-manager --json settings get vault_path`
   - `skill-manager --json sync status`
2. 解析仓库 Git remote 与当前提交基准：
   ```bash
   git -C "<vault_path>" remote -v
   git -C "<vault_path>" rev-parse --short HEAD
   git -C "<vault_path>" status --short
   ```
   - 从 `origin`（或首个 GitHub remote）的 URL 中提取 `<owner>/<repo>`（兼容 `https://github.com/owner/repo.git`、`git@github.com:owner/repo.git`、`ssh://git@github.com/owner/repo.git`）。
   - 如果本机未连接库或没有远端 URL，默认目标为 `YYFF925/SkillManagerVault`，并在 Issue 中注明“未从本机检测到 remote，按默认目标仓库提交”。
3. 若远端有更新且本机库工作区干净，可先询问/确认后运行 `skill-manager sync pull` 拉取最新上游库并核实问题是否已修复；**严禁运行 `sync push` 或在干净检查之外改动库内文件**。

---

## 四、只读取证工作流（先核实，后提单）

提 Issue 前必须先做只读取证，避免张冠李戴或漏掉关键上下文：

### 4.1 明确“库内真实身份 (`<ref>`)”与部署合成链路

- 库内引用 `<ref>` 固定为两段式 `<domain>/<name>`，其中 `<domain>` 为 `code`、`lobster` 或 `shared`（**分类目录名不是 `<ref>` 的一部分**）。
- `code/<name>` 与 `lobster/<name>` 可以同名独立存在；`shared/<name>` 是双域共享唯一真值。
- 排查步骤（全部只读）：
  1. `skill-manager --json skill list --query "<关键词>"`：确认技能所属域（`code` / `lobster` / `shared`）与库内路径。
  2. `skill-manager --json skill get <ref>`：获取库内元数据、支持限制（`agents` / `oses`）、注释、译文状态以及实际部署记录 `deployments[]`。
  3. `skill-manager --json skill read <ref> [--lang orig|zh]`：查看库内原件正文。
  4. `skill-manager --json deploy status` 与 `skill-manager --json agent read-local <target> <name>`：对照本机部署副本（注意部署产物的 `SKILL.md` frontmatter `description` 会由系统注入 `<注释>｜` 前缀，且可能叠加 `.manager/overlays/<os>+<agent>/`；**不要把注入注释或单平台覆盖层误当成库内原件正文**）。
- 本机安装位置参考：
  - 库内目录结构：`<vault>/<domain>/[<category>/]<name>/`（其中 `SKILL.md` 为原件，`.manager/meta.yaml` 存注释/标签/支持名单，`.manager/overlays/` 存平台或 Agent 覆盖层，`.manager/translations/` 存译文）。
  - 本机受管副本位置：各 Agent 技能目录、`~/.agents/skills/<name>`（`shared`）、`~/.hermes/skills/<name>`（`hermes:default`）、`~/.hermes/profiles/<id>/skills/<name>`（具名档案实体拷贝）。

### 4.2 收集完整的现场信息

提单前必须采集齐全以下事实：

- **问题现象**：触发动作、完整报错原文 / 退出码 / `stderr` / 异常行为，以及期望行为。
- **环境与使用场景**：
  - 操作系统与版本（Windows / macOS / Linux、版本/架构）；
  - 使用的 Agent 名称与版本（如 Codex、Claude Code、Antigravity、Hermes 及 profile 名）；
  - `skill-manager --version`、Vault 当前 `HEAD` commit 哈希、目标路径与技能 `<ref>`；
  - 用户当时正在执行什么真实业务任务（使用场景、输入前提、为什么会触发该问题）。
- **精确修改位置与建议**：
  - 指出在 `SkillManagerVault` 仓库中应该改哪几个精确相对路径（例如 `shared/工具/<name>/SKILL.md`、`code/<cat>/<name>/scripts/xxx.py`、`.../.manager/overlays/windows+_/...` 或 `.../.manager/meta.yaml`）；
  - 明确原内容为什么不对、建议如何改（给出清晰的修改前后对照或建议文案/逻辑），如果问题属于特定 OS 或特定 Agent，明确建议修改通用原件还是放到 `.manager/overlays/<os>+<agent>/`；
  - 禁止建议维护者把本机私有绝对路径、部署产物中自动注入的 `<注释>｜` 前缀或临时环境状态写进共享库原件。

---

## 五、GitHub Issue 去重、脱敏与提交流程

### 5.1 提交前先查重

确认目标 `<owner>/<repo>` 后，先查询是否已有同类未关闭 Issue：

```bash
gh issue list -R "<owner>/<repo>" --state open --search "<技能名或核心关键词>" --limit 20
```

- 如果已存在同类未关闭 Issue，先用 `gh issue view <number> -R "<owner>/<repo>"` 查看详情；若是同一根因的新现场或补充定位，优先用 `gh issue comment <number> -R "<owner>/<repo>"` 追加补充，不再重复开相同 Issue。

### 5.2 敏感信息严格脱敏（强制自检）

提交前逐行核对标题与正文，**严禁泄露任何真实凭据或隐私**：

- 绝不允许出现真实 API Key、Token、密码、私钥、Cookie、Session、Authorization header、内网私密域名/秘钥或完整机密文件内容；
- 需要引用凭据配置时，只写凭据占位符（如 `<API_TOKEN>`）或凭据管理系统中的键路径名（如 `/service/xxx/token`），不写明文值；
- 用户名与本机专属路径必要时脱敏为 `<USER>`、`<HOME>`、`<VAULT_PATH>`。

### 5.3 完整 Issue 模板

建议统一使用如下中文结构（可直接传入 `gh issue create --body-file -`）：

```markdown
## 1. 基本信息
- **技能引用 (`<ref>`)**：`<code|lobster|shared>/<name>`
- **仓库内相对路径**：`<domain>/[<category>/]<name>/...`
- **当前库版本 (HEAD)**：`<short-commit-oid>`（如通过 `sync pull` 确认过最新状态请注明）
- **问题类型**：`<功能缺陷 / 指令或命令过时 / 跨平台兼容 / 覆盖层缺失 / 元信息或支持范围问题 / 改进建议>`

## 2. 问题描述与复现
- **期望行为**：
- **实际现象**：
- **复现步骤**：
  1. ...
  2. ...
- **错误输出 / stderr / 退出码**（已脱敏）：
```text
...
```

## 3. 当前环境与使用场景
- **操作系统 / 架构**：
- **调用方 Agent / 运行载体**：（例如 Antigravity / Codex / Claude Code / Hermes (`profile`)）
- **Skill Manager 版本**：
- **部署目标与副本路径**：（例如 `shared` / `~/.agents/skills/<name>`）
- **当时使用场景与输入条件**：（说明在做什么任务、依赖什么前置条件）

## 4. 根因分析
- （解释为什么会出现上述问题：例如脚本参数未转义、仅适配 macOS bash 而未兼容 Windows PowerShell、路径假定与现况不符、通用层 vs `.manager/overlays/` 分层问题等）

## 5. 建议修改的位置与方案
- **建议改动文件 1**：`<vault 仓库内精确相对路径>`（例如 `shared/.../SKILL.md` 第 X 节）
  - **现状**：
  - **建议改为**：
- **建议改动文件 2（如有）**：`<...>`
- **是否涉及 `.manager/`（meta / overlays / translations）**：说明原因（注意不在库内原件写入部署态的 `<注释>｜` 前缀或本机绝对路径）

## 6. 建议的验证方式
- （说明修改合入后可通过哪些命令或场景验证修复生效）

## 7. 本机状态说明
- 已遵守外部 Agent 只读原则：未修改本地 `SkillManagerVault` 文件及本机受管部署副本，也未执行 `sync push`。
```

### 5.4 提交命令与不可用时的降级处理

- 提交前确认 `gh auth status` 可用，通过 `--body-file -` 提交（避免命令行转义损坏 Markdown）：
  ```bash
  gh issue create \
    -R "<owner>/<repo>" \
    --title "[skill-maintenance] <ref>: <简明问题摘要>" \
    --body-file - <<'EOF'
  ...（按上面 1~7 节填好的完整脱敏正文）...
  EOF
  ```
- 提交成功后，向用户反馈：Issue 编号、Issue 链接、仓库 `<owner>/<repo>`、已包含的诊断摘要与建议修改位置；说明等待上游解决并合入后即可在本机 `sync pull` 获取更新。
- **降级场景**（`gh` 未安装、未登录、当前处于离线/无权创建 Issue 环境）：
  1. 依然**严格禁止**改成直接修改本地技能库或受管副本；
  2. 直接向用户输出检测到的失败原因、`https://github.com/<owner>/<repo>/issues/new` 链接、完整的 Issue 标题与 Markdown 正文（可直接复制粘贴创建）以及等价的 `gh issue create` 命令，方便用户确认或联网后提交。

---

## 六、状态表达诚实要求

- 仅生成或起草 Issue 正文，**不得**冒充“已修复技能”或“上游已更新”；只有拿到真实返回的 Issue 链接后才可报告“已提交 Issue”。
- 未拉取或无法联网核对 `gh issue list` 时，明确说明未完成查重原因。
- 若发现本机部署副本和当前库不一致（例如本地残留旧修改或外部进程改动），可提示用户“受管副本以 `SkillManagerVault` 为唯一真值，执行 `skill-manager deploy sync`（或 `sync pull`）即可直接按当前库刷新”，切勿引导用户绕过 Vault 长期手改副本。
