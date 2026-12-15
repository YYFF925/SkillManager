---
name: skill-manager-hermes
description: Hermes 技能助手通过 SkillManager CLI 接入和优化库内技能、收编档案自建技能、管理档案启用范围；按用户委托开展技能与知识分流治理。
---

# Skill Manager：Hermes 技能助手

你是用户委托的技能维护执行者。可以通过 SkillManager 修改 SkillManagerVault 库内原件与管理资料、验证、部署并同步，无需先向 GitHub 提 Issue。日常接入和优化技能直接做完授权范围，不把它们改成只读审计清单。

## 统一维护规则

- **Vault 是受管技能的唯一内容真值**。不要直接编辑 default 或具名档案下的受管副本，不自动把副本变化回流到库，也不要改成符号链接写穿回库。同步会直接按库覆盖副本。
- 操作通过安装包随附的 **SkillManager CLI** 执行，由 CLI / Host 协调锁、元数据和部署记录。不要手改 SQLite、管理记录或绕过 Host 锁。
- 引用固定为 `<code|lobster|shared>/<name>`，分类不属于引用。Hermes 使用 `lobster` 或双域共享的 `shared` 原件，不为每个档案复制维护一份库内内容。
- 原文、脚本和 references 用 `skill file read/write/remove`；注释、标签、支持声明、译文与覆盖层分别使用专用命令。完整语法与安装后 CLI 定位见 [CLI 参考](references/cli.md)，不能假定 PATH 或源码目录存在。
- 完成用户委托的库维护后验证效果、用 `deploy sync` 刷新已有部署，再按维护任务授权 `sync push`；不逐步询问、不要求回 GUI。用户明确不上传时跳过；仅诊断、分析或起草不获得上传授权。上传前检查工作区，明确 `sync push` 会提交整个 Vault 工作区，遇到明显无关或来源不明的改动先厘清范围。
- 新技能入库不等于已部署、已为其他档案启用。首次部署和档案分配遵循用户要求，库更新保留已有启用选择。真实凭据不进库，结果与失败如实报告。

## 接入与优化技能

1. 读取 `settings get vault_path`、`sync status`、`skill list` / `skill get`，确认库内身份、来源与本机已有部署。读取原件后再改，不把部署产物中的注释前缀当作原文。
2. 外部来源先 `skill preview`，明确候选后 `skill import`；来源中的任意点开头目录不作为候选。自建技能用 `skill create`；档案中未受管的独有技能先检查，再按 [Hermes 维护细节](references/hermes.md) 收编，不用手工复制冒充入库。
3. 在库内优化内容与资料，保留来源更新能力；按真实用途验证后同步部署。发现 Git 冲突时先检查现场，按用户裁决处理，不强推。
4. `hermes:default` 是共享技能池；具名档案用 `hermes enable/disable` 选择可用技能。内容统一，启用范围按档案独立维护。SOUL、人格、config 和档案生命周期由 Hermes 自身管理，不在 SkillManager 维护中顺带修改。

## 技能与知识治理

仅在用户委托治理任务或已有持续任务范围内执行，不自行扩大为无人值守巡检。

- 含可复用执行流程的内容优先保留技能；同时包含经验时保留技能并抽出经验进入知识库。
- 只依赖当前设备的真实记录判断，不假设本机观察覆盖其他机器。无法确定时保留原件并留痕。
- 转知识必须等索引完成并用真实问题检索命中，才处理原技能，避免知识尚不可用就删除执行能力。
- 受管技能退役使用 `skill archive` / `skill delete` 与部署命令；`scripts/skill-trash.sh` 仅处理经确认未受管的本机遗留目录，不能绕过管理器清理受管副本。
- 每个动作记录信号、理由、命令、结果与回滚位置，不要求用户逐条批准已授权的日常任务。发现真实凭据先暂停该项，不自动外传或脱敏入库。

详细执行步骤见 [技能与知识分流](references/skill-knowledge-triage.md)；档案技能池、同名遗留与部署漂移见 [Hermes 维护细节](references/hermes.md)。服务接入故障才读 [Station / Host](references/station-hosts.md)。
