---
name: skill-manager-maintenance
description: 编码 Agent 使用 SkillManager CLI 接入、创建、优化和管理 SkillManagerVault 技能，维护管理资料、上游、部署与工具中心；新电脑安装和 Host 接入也使用本技能。
---

# Skill Manager：编码侧管理

用户委托你维护技能库时，直接完成库内修改、验证和部署。外部 Agent 可以维护 Vault，无需先向 GitHub 提 Issue。仅诊断或分析的任务不自动扩大为修改任务。

## 维护边界

- **SkillManagerVault 是受管技能的唯一内容真值**。修改库内原件，不直接修改各 Agent、共享目录或 Hermes 档案下的受管部署副本，不自动回流副本变化，不用符号链接写穿回库。
- 管理操作通过安装包随附的 **SkillManager CLI** 执行，Host 在运行时由 CLI 转发协调。不要绕过 Host 锁手改文件、SQLite 或部署记录。
- 技能引用是 `<code|lobster|shared>/<name>`，分类不属于引用。`shared` 是一份双域共享原件，不是共享部署目录；跨域同名技能不能混认。
- `code` 与 `lobster` 各自遵循管理域边界；只在用户要求范围内入库、首次部署或启用新档案，不因维护现有技能扩散使用范围。

## 工作路径

1. 按 [CLI 参考](references/cli.md) 定位实际安装的同版本 CLI，读取 `settings get vault_path`、`sync status`、`skill list` 与 `skill get`，确认原件、来源和已有部署。GUI 无需运行；找不到程序或库就如实说明。
2. 正文和辅助文件用 `skill file read/write/remove`；注释、标签、支持声明用 `skill set` 等专用命令；译文和适配内容用 `skill translation` / `skill overlay`。不要把部署时自动注入的中文注释前缀写回原件。
3. 新技能走 `skill preview` / `skill import`、`skill create`，本机未受管技能走 `skill adopt`。来源候选跳过任何点开头目录，不手动绕过。已有来源保留原名与来源记录；检查上游和采用更新是分开的动作。
4. 按实际用途验证本次改动，再执行 `deploy sync` 刷新本机已有部署。新增技能的首次部署须在用户要求范围内明确执行。
5. 用户委托按本技能完成库维护时，维护收尾包含 `sync push`，不逐步询问、不要求回 GUI。用户明确不要上传时跳过；仅分析、只读诊断或起草不获得上传授权。上传会提交当前 Vault 工作区全部改动，先检查状态，发现明显无关或来源不明的改动时先厘清范围。

Git 拉取冲突交 Agent 检查、按用户裁决处理，不能用强制推送或覆盖掩盖冲突。保存、部署、上传分别报告实际结果；失败不冒充完成。真实凭据与私人环境配置不写入共享技能。

## 按需资料

- 目录、`.manager`、翻译/注释/覆盖层、上游合并、工具登记与验证回写：[Vault 维护规则](references/vault.md)。工具真实安装与更新由 Agent 执行，读取真实版本后才回写。
- 新机器安装、clone、启动 Host、配对及管理 CLI 登录：[安装接入](references/install.md)。安装任务不等于库维护或上传授权。
- 管理站、多机配对与故障：[Station / Host](references/station-hosts.md)。Host 留在被管理机器，管理站不存 Vault。

Hermes 专属的档案治理、未受管自建技能收编和技能/知识分流使用 `skill-manager-hermes`；两份技能遵循相同的 Vault 与上传边界，按调用方场景选择入口。
