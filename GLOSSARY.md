# Skill Manager

Skill Manager 管理用户维护的 Skill 库，并将 Skill 部署到 Code Agent（编码代理）和 Lobster Agent（龙虾代理）。以下术语依据本项目需求对话整理；历史实现中的概念不自动成为本项目术语。

## Language

**Skill（技能）**:
被独立维护的能力单元。编码技能在 SkillManagerVault 编码库中维护并部署；Hermes 技能可以先只存在于档案现场，升格后才进入龙虾库。

**SkillManagerVault（统一技能库）**:
名称于 2026-10-16 由用户统一。
用户拥有并持续维护的唯一逻辑技能库，内含编码与龙虾两个管理域以及预设、指令源、工具共享资料。各电脑的本地克隆属于同一个 SkillManagerVault，通过它自己的远端共享内容，不是彼此的技能上游，也不各建一套独立中央库。

**Library（技能库）**:
SkillManagerVault 中按管理域划分的 Skill 集合，包含技能内容及其 Manager layer（管理层）；编码库与龙虾库属于同一个 SkillManagerVault，不是两个独立的 Git 仓库。编码库技能仍须先进入编码库再部署给编码 Agent。龙虾库不再是 Hermes 技能存在的前提：档案现场可以有未升格技能；只有升格后的技能才进入龙虾库并随库跨机维护。详见 [004](specs/004-hermes-archive-center/spec.md)。

**Upstream repository（上游仓库）**:
为某个库内技能提供来源内容及后续版本的仓库，来源关系保存在 SkillManagerVault 中并随库共享。上游也可以由用户自己维护或托管在 Gitea，角色由内容流向决定，不按作者或托管平台区分。

**Manager layer（管理层）**:
软件为 Skill 维护的中文正文翻译、标签、中文注释、Agent（代理）与 OS（操作系统）支持声明，以及 overlays（Agent 与系统专用覆盖内容）。

**Tag（标签）**:
附加在 Skill 上的组织标记；同一个 Skill 可以拥有多个标签。编码库与龙虾库共用标签名称，各库分别筛选，全库重命名同时作用于两库。

**Category（分类）**:
由分类文件夹名称表达、用于快速聚类 Skill 的组织归属，最多一级；分类层级不限制技能内部文件目录。分类栏顺序为「全部分类」、紧邻的「未分类」（仅当存在未分类技能时显示）、其余具名分类。「全部分类」与「未分类」不可重命名或拖动排序。凡展示分类栏的模块（技能库、预设成员浏览、Hermes 档案等）都提供同一套新建、重命名与排序入口。

**Skill archive（技能归档）**:
把暂时不用的技能移出正常技能库、完整保留目录与管理层资料的存放方式。归档位置为 SkillManagerVault 的 `archive/<domain>/[<category>/]<name>/`，随库同步。归档后不出现在正常列表；若该技能已有受管部署，归档前必须全部卸载，失败则不归档。还原保留原分类与标签，不自动重新部署。从归档删除需二次确认。

**Preset（预设）**:
保存为可复用组合的一组 Skill，便于按组部署；不改变技能目录，同一技能可加入多个预设。组合定义随库跨电脑同步，部署状态由各机器分别维护。部署时增加该组技能并保留 Agent 已有其他技能；撤销时按成员批量撤销，库内技能保留，不追踪部署来源预设。不按唯一当前预设互斥切换。

**Chinese body translation（中文正文翻译）**:
Skill 原始正文的中文表达，用于管理器阅读，不作为部署正文；上游原文变化后译文保留并提示待更新。

**Chinese comment（中文注释）**:
部署后展示在 Agent（代理）的技能名称旁、帮助用户快速理解用途的简短中文解释，一般不超过 20 字。

**Support declaration（支持声明）**:
Skill 对其支持的 Agent 与 OS 范围的声明；未声明的范围视为全支持，用户可以修改。Agent 不适用时不提供部署，预设批量部署自动过滤；当前系统不适用时技能整项变灰且禁止部署。支持声明不能绕过技能所属库的部署管理域边界。

**Overlay（覆盖层）**:
Skill 中为特定 Agent 或系统准备的专用内容，适用于自建及有上游的技能；部署时按目标 Agent 与当前系统选择相应内容，支持替换原技能文件。有上游时可在 `.manager` 中维护本地适配；上游提供同项内容时直接采用上游值，未提供管理资料时本地资料保留。
_Avoid_: overly

**Deployment（部署）**:
将库内 Skill 提供给本机指定目标使用的动作及其合成副本，部署记录是本机状态。共享目录和 Hermes default 也是部署目标，不是另一套 SkillManagerVault。

**Adoption（收编）**:
将 Agent 中已有的 Skill 纳入 SkillManagerVault，并接管其在原 Agent 中的部署的动作；后续以库内容更新受管部署；同一库内已存在同名技能时应提示并阻止收编，不覆盖库内原件。

**Vault sync（库同步）**:
同一个 SkillManagerVault 在各电脑本地克隆与其远端之间共享技能内容和管理成果的流程，不重新执行上游入库或重绑技能来源。本机使用状态与刷新边界见 [ADR 0001](docs/adr/0001-library-and-local-state.md)，上传同意规则见正式规格 FR-038。

**Upstream update（上游更新）**:
将来源仓库的新版本应用到 SkillManagerVault 的过程；包括用户自维护的 Gitea 来源，均须展示变化并经用户确认。

**Upstream additions（上游新增）**:
已登记来源仓库后来出现的新技能候选，不等于其中所有尚未入库的技能，也不等于已经完成入库或部署。只有明确“不入库并记住”才形成拒绝决定，未选择或返回不算拒绝。来源仓库中位于 `.agents/skills/` 下的技能不进入新增候选。

**Hermes profile（Hermes 档案）**:
Hermes 中独立的配置与数据目录，各 Agent 可使用各自档案运行。档案是该 bot 的技能现场：未升格技能直接在档案里阅读和修改；已升格技能以库为跨机原件，部署到档案后锁定。定义参见 [Hermes 官方档案说明](https://hermes-agent.nousresearch.com/docs/user-guide/profiles)。行为以 [004](specs/004-hermes-archive-center/spec.md) 为准（取代 002 中「档案详情只读、编辑回技能库」）。

**Promotion（升格）**:
把某档案现场中的技能纳入 SkillManagerVault 龙虾域，成为可跨机维护的库管技能，并在已部署的 Hermes 副本上锁定。未升格技能不进库、不随库同步。

**Core SOUL（核心 SOUL）**:
档案自己的 `SOUL.md`：短身份、语气、永远成立的底线。每轮都在。Skill Manager 不以库内 `hermes-identity/` 覆盖这份文件（002 FR-061 的覆盖合同仍撤回）。

**SOUL fragment（SOUL 片段 / 渐进式 SOUL）**:
属于某个档案的一条常驻义务（标题、包含短语、可选排除短语、触发说明、正文）。平时不进每轮上下文；本轮用户原话命中包含短语（且未命中排除）时才带上，同一会话内一旦带过则后续轮保持有效。用来解决「SOUL 不够 bot 不守规范」和「SOUL 太长每轮都进上下文」。不是技能，也不是单独的「规则」类型。匹配规则见 [004](specs/004-hermes-archive-center/spec.md)。

**Hermes identity（Hermes 人格源）**:
已撤回的**整份覆盖**能力：不再用库内 `hermes-identity/` 无条件覆盖各档案 `SOUL.md`。档案选择显示名仍优先读 `profile.yaml` 的 title，可回退读取核心 `SOUL.md` 首标题。不管理 `config.yaml`、`agent.system_prompt` 或档案生命周期。渐进式 SOUL 片段是 004 的新层，不是这份覆盖合同改名。

**Tool record（工具登记）**:
工具中心的共享资料（登记条目、简介、维护指南、版本检查命令）与本机安装记录（版本、安装方式、路径、检查状态）的组合；共享部分随 SkillManagerVault 同步，安装记录各机独立。工具程序本身不在同步范围，实际安装由外部 Agent 执行。版本检查命令由 Agent 按工具实际情况编写，软件执行命令并对比版本，不内置按来源类型的解析。

**Host（本机管理服务）**:
每台安装了 Skill Manager 的电脑上的本机服务：统一操作入口、任务协调、事件、与管理站的密钥对接、以及内置管理 Agent 的运行。Vault、部署、Hermes 目录与 SQLite 仍在这台机器。定义见 [ADR 0002](docs/adr/0002-host-management-station-and-agent.md)。

**管理站（统一管理站）**:
远程入口：一次登录、用设备密钥对接各机 Host、登录后切换设备并打开**当前那一台**的完整 Skill Manager 界面。不持有 Vault，不在同一屏里总览所有设备。发布形态不限定为 Docker；怎么装见 [docs/user/station.md](docs/user/station.md)。定义见 [ADR 0002](docs/adr/0002-host-management-station-and-agent.md)。

**内置管理 Agent（管理 Agent）**:
Skill Manager 产品内的对话式管理能力，跑在当前设备的 Host 上，经 GUI 或管理站网页使用。不是设置页里的「内置 Agent 名单」（那些是部署目标），也不是把任务复制到软件外的编码 Agent。定义见 [ADR 0002](docs/adr/0002-host-management-station-and-agent.md)。

**安装 Skill（SkillManager 安装 Skill）**:
给新机器上已有的编码 Agent 使用的技能，指导 clone SkillManagerVault、配置并启动 Host、对接管理站，并登录所用的 ACP 兼容 CLI（任意第三方模型由该 CLI 决定；清单外 CLI 用 `host agent-cli` 登记）。与配套维护 Skill 分开：后者管库内技能与工具，前者把 SkillManager 接到一台电脑上。定义见 [ADR 0002](docs/adr/0002-host-management-station-and-agent.md)。

**内置管理说明**:
Host 注入到内置管理 Agent 所用 CLI 的短说明（仓库源 `skill-manager/assets/skills/skill-manager-builtin-agent/`）：上下文已在消息里、细节用 ACP 工具查、003 的确认与上传规则。由 Host 写入该 CLI 的 skills 搜索目录（或 ACP 初始化文本）。**不是**用户 SkillManagerVault 里的技能，不入库、不出现在技能列表、不可部署。不是查询 API（查询走 JSON CLI 工具），也不是配套维护 Skill 或安装 Skill。定义见 [ADR 0002](docs/adr/0002-host-management-station-and-agent.md) 与 specs/003 `research.md` D14–D15。

**Maintenance skill（配套维护 Skill）**:
随 Skill Manager 开发维护的单一技能，内容涵盖库维护规范、CLI（命令行）使用参考与工具安装登记流程；从本项目仓库作为普通上游技能入库与更新，软件生成的维护任务说明引用该技能路径而非内联规范全文。

（003 实现核对，2026-11-11：Host / 管理站 / 内置管理 Agent / 安装 Skill / 内置管理说明 与 ADR 0002 及代码 crate/资产路径一致，无新术语。）
