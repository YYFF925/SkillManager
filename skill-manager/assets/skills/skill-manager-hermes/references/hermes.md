# Hermes 本机技能与档案

## 先辨认原件与副本

用 `skill list` / `skill get <ref>` 找到真实库内路径和 `deployments[]`，再用 `agent local-skills hermes:default`、`hermes profiles`、`hermes list <profile>` 核对本机。目录名相同不等于同一库内身份，不能仅看哪份修改时间较新就覆盖库。

- 受管技能：只在 Vault 原件上通过 CLI 维护，再 `deploy sync`；部署漂移不自动并回库。
- 未受管技能：先读正文、辅助文件和依赖，再用 `skill adopt hermes` 或 `skill adopt-hermes <profile> <name>` 收编。具体参数先查 CLI 参考与 `--help`。收编后在库内完善注释、分类、标签和支持范围。
- 同名遗留目录：先确认记录实际指向、是否受管和是否有独有内容。不能先按名称批量删除。用户要求恢复副本中的某段经验时，先展示差异与范围，再把明确保留的内容作为一次库内 CLI 修改完成；不自动整份反向覆盖。

## default 技能池与具名档案

1. 技能先部署到 `hermes:default`。
2. 具名档案通过 `hermes enable <profile> <name>` / `hermes disable <profile> <name>` 管理启用。
3. 库内更新后 `deploy sync` 刷新 default 及已启用档案的受管内容，不为其他档案自动启用新技能。
4. 具名档案使用实体副本；不要把部署改成符号链接，也不要把 `HERMES_HOME` 设成某个具名档案来冒充根目录。

SkillManager 不管理 Hermes 的 SOUL、config、人格或档案生命周期。技能助手的日常维护授权不包含顺带修改审批配置、升级 Hermes 或重启网关。

## 防止原生自动改进写错位置

Hermes 的后台评审、curator 和技能写工具可能改动运行副本；受管副本的改动会被 SkillManager 同步覆盖。不要把某个历史版本的 pin / lock / external_dirs 行为当成跨版本保证。需要调整原生自动改进策略时，先核对本机版本和实际行为，并在用户授权范围内处理；技能改进仍通过本技能定位 Vault 原件后调用 CLI。

## 退役与回滚

- 受管技能使用 `skill archive` 保留库内资料并撤销部署；仅禁用一个档案用 `hermes disable`；仅撤销部署用 `deploy undo`。不手动搬走受管目录。
- 确认未受管的本机遗留目录才用 `scripts/skill-trash.sh rm <path> --reason <原因>`；记录返回的回滚 ID，需要时 `restore <ID>`。不要把脚本用于 Vault、受管副本或整个 profile。
- 做技能转知识时，先确认知识已可检索，再按以上对应路径处理原技能。
