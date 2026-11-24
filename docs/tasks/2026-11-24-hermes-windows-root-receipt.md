# 回执：本机 Hermes 的根目录与技能读取位置

- 日期：2026-11-24
- 机器：本机（Windows 11 专业版，Build 26300）
- 调查方式：只读。我没有主动创建、修改、删除任何文件、配置、环境变量、注册表；没有运行部署、撤销、启用、禁用、改目录、更新、启停类命令。按任务书运行的 `hermes` 与 `skill-manager` 只读命令自身产生了少量日志和字节码缓存，明细见 §3 末尾「只读约束核对」。
- 写入位置：本机没有 SkillManager 项目仓库，按约定写到桌面。依据见 §3 末尾「回执位置」。
- 标注约定：【事实】= 本次命令直接观察到；【推断】= 由事实推出，未直接观察；【未能确认】单列在 §4。

## 1. 结论

**两者不矛盾的原因**：Skill Manager 把技能写进真实目录 `C:\Users\fei\.hermes\skills`。Hermes 的根目录是 `C:\Users\fei\AppData\Local\hermes`，它读取的 `<根目录>\skills` 这个位置上放的是一个 junction（目录联接），指回 `.hermes\skills`。Hermes 扫描 AppData 路径时，看到的就是 Skill Manager 写入的那批文件。

| 结论 | 性质 | 依据 |
|---|---|---|
| Hermes 实际根目录是 `C:\Users\fei\AppData\Local\hermes` | 事实 | 项 1、4、6 |
| default 档案的本机技能目录是 `C:\Users\fei\AppData\Local\hermes\skills`。它是 junction，真实位置是 `C:\Users\fei\.hermes\skills`，两处是同一批文件 | 事实 | 项 2、3、4 |
| `C:\Users\fei\.hermes` 是真实目录，不是链接；它现在不承担 Hermes 根目录的角色，Hermes 自己的文件一个都不在里面 | 事实（目录属性与文件清单） | 项 2、9 |
| Skill Manager `agent:hermes` 的部署目录（`.hermes\skills`）与 Hermes 的读取目录（`AppData\Local\hermes\skills`）路径字符串不同，实际是同一目录，所以一致 | 事实 | 项 2、3、7、10 |
| 假设 A 成立，链接在 AppData 一侧：`AppData\Local\hermes\skills` 指向 `.hermes\skills` | 事实 | 项 2 |
| 假设 B 不成立：`config.yaml` 的 `skills:` 段没有 `external_dirs` | 事实 | 项 5 |
| 假设 C 不成立：`C:\SoftWare\AI\Hermes` 确实是实际运行的代码，但它的根目录同样是 AppData | 事实 | 项 6 |
| 假设 D 不成立：`agent:hermes` 部署的 60 个技能全部出现在 `hermes skills list` 里 | 事实 | 项 10 |
| 这份一致性完全依赖 2026-09-06 19:38:41 创建的那个 junction。没有它，`agent:hermes` 会把技能写进 Hermes 不读的目录 | 推断（由“路径不同、只靠 junction 汇合”推出；没有做去掉 junction 的验证） | 项 2、7 |

同一根因的两个附带现象：

- 【事实】同一批 71 个技能，在「Agent 检测」视角（`agent:hermes`）受管理 60 个，在「Hermes 档案」视角（`hermes:default`）受管理只有 6 个，其余 65 个显示为未受管的 `local`。（项 7）
- 【事实】`agent detect` 给 `hermes` 的 `instructions_target` 是 `C:\Users\fei\.hermes\AGENTS.md`，而 Hermes 根目录下没有 `AGENTS.md`。【推断】经这条路下发的指令 Hermes 读不到；本次只核对了文件是否存在，没有核对 Hermes 读取 `AGENTS.md` 的逻辑。

## 2. 环境

| 项目 | 值 | 来源 |
|---|---|---|
| 系统 | Microsoft Windows 11 专业版，Version 10.0.26300，Build 26300，64 位 | `Get-CimInstance Win32_OperatingSystem` |
| PowerShell | 7.6.4（Core），本次命令均用它执行；另有 Windows PowerShell 5.1 | `$PSVersionTable` |
| Hermes | v0.23.3（2026.9.24），commit `caafe5389ae5`，Install method git，Install directory `C:\SoftWare\AI\Hermes`，Python 3.14.9 | `hermes --version` |
| Skill Manager | 0.1.14 | `skill-manager --version` |

补充：【事实】检出目录 `C:\SoftWare\AI\Hermes` 的 HEAD 是 `caafe5389ae585ef77387a962aee05b1bcf17029`（2026-11-19 提交），`git describe` 为 `v0.23.3`；背景提到的提交 `40fbb0f3c6`（2026-06-03，`fix(constants): use windows native default hermes home`）是它的祖先（`git merge-base --is-ancestor 40fbb0f3c6 HEAD` 退出码 0）。

## 3. 逐项调查结果

### 与任务书不一致的执行方式

1. 所有 PowerShell 命令以 `pwsh -NoProfile -NonInteractive` 运行，不加载配置文件；`$PROFILE` 文件是直接读取检查的。
2. 项 2 发现链接后，项 3 的递归命令只在真实目录 `C:\Users\fei\.hermes\skills` 上运行，没有对 junction 路径递归（遵循“不要深入它”）。两条路径的等价性改用逐文件比对来证明。
3. 项 4：`hermes version` 在这个版本里不是有效命令，改用 `hermes --version`。AppData 下没有 `hermes-agent` 目录，Python 导入检查在启动器实际使用的源码目录 `C:\SoftWare\AI\Hermes` 下运行，并加了 `-B`（不写字节码缓存）。
4. 项 5：没有用 `-Context 0,25`（会把 `skills:` 段之后的其他配置一并打印出来），改用只打印顶层 `skills:` 段的脚本。
5. 项 7：`skill-manager` 不在 PATH 上，定位到 `C:\SoftWare\AI\Skill Manager\skill-manager.exe` 后用绝对路径调用。
6. 项 8：先于任何 `hermes` 命令执行，避免我自己的命令污染日志；统计范围扩展到 `logs` 下全部文件，并同时匹配 `\` 和 `/` 两种分隔符。
7. 更正：项 8 我第一次统计时，脚本里的正则转义在传递过程中被折叠，实际只匹配了 `/`，因此得出“AppData 形式 0 条”。重做后是 20 条，下文以重做结果为准。

### 项 1 `HERMES_HOME` 的来源和作用范围

命令：

```powershell
$env:HERMES_HOME
[Environment]::GetEnvironmentVariable('HERMES_HOME','User')
[Environment]::GetEnvironmentVariable('HERMES_HOME','Machine')
# 四个 $PROFILE 位置是否存在、是否含 HERMES（pwsh 7 与 powershell.exe 5.1 各查一次）
Get-ChildItem Env: | Where-Object Name -like 'HERMES*'
```

关键输出：

```text
$env:HERMES_HOME（pwsh 7 -NoProfile）          C:\Users\fei\AppData\Local\hermes
$env:HERMES_HOME（powershell.exe 5.1 -NoProfile） C:\Users\fei\AppData\Local\hermes
用户级（HKCU\Environment）                      C:\Users\fei\AppData\Local\hermes
机器级                                          （未设置）
$PROFILE                                        pwsh 7 四个位置全部不存在；5.1 四个位置全部不存在
HERMES_DESKTOP_HERMES_ROOT=C:\SoftWare\AI\Hermes
HERMES_GIT_BASH_PATH=C:\Users\fei\AppData\Local\Programs\Git\bin\bash.exe
HERMES_HOME=C:\Users\fei\AppData\Local\hermes
```

四个配置文件位置：`Documents\PowerShell\Microsoft.PowerShell_profile.ps1`、`Documents\PowerShell\profile.ps1`、`%LOCALAPPDATA%\Microsoft\PowerShell\7\Microsoft.PowerShell_profile.ps1`、`%LOCALAPPDATA%\Microsoft\PowerShell\7\profile.ps1`，以及 5.1 对应的四个位置。用户级还持久化了另外两个变量（上表后三行中的前两个），机器级没有任何 `HERMES*`。

结论：【事实】`HERMES_HOME` 是持久化的用户级环境变量，不是由 PowerShell 配置脚本设置的。【推断】图形界面程序同样能拿到它（用户级环境变量对该用户的所有进程生效）。

### 项 2 两个目录的性质

命令：

```powershell
foreach ($p in 'C:\Users\fei\.hermes','C:\Users\fei\AppData\Local\hermes') {
  Get-Item $p -Force | Select-Object FullName, LinkType, Target, Attributes, CreationTime, LastWriteTime
  Get-ChildItem $p -Force | Select-Object Mode, LinkType, Target, CreationTime, Name
}
foreach ($p in 'C:\Users\fei\.hermes\skills','C:\Users\fei\AppData\Local\hermes\skills') {
  Get-ChildItem $p -Force | Select-Object Mode, LinkType, Target, Name
}
fsutil reparsepoint query 'C:\Users\fei\AppData\Local\hermes\skills'
```

关键输出：

```text
路径                                   LinkType    Target                         Attributes                 创建时间
C:\Users\fei\.hermes                   （空）                                      Directory                  2026-07-23 23:53:23
C:\Users\fei\AppData\Local\hermes      （空）                                      Directory                  2026-07-23 22:01:12
C:\Users\fei\.hermes\skills            （空）                                      Directory, Archive         2026-07-23 21:46:23
C:\Users\fei\AppData\Local\hermes\skills  Junction  C:\Users\fei\.hermes\skills     Directory, ReparsePoint    2026-09-06 19:38:41
```

`fsutil reparsepoint query` 的原始输出：

```text
Reparse Tag Value : 0xa0000003
Tag value: Microsoft
Tag value: Name Surrogate
Tag value: Mount Point
Substitue Name offset: 0
Substitue Name length: 62
Print Name offset:     64
Print Name Length:     0
Substitute Name:       \??\C:\Users\fei\.hermes\skills
```

`C:\Users\fei\.hermes` 的全部条目（`LinkType` 全为空）：

```text
da---  创建 2026-07-23 21:46:23  skills
d----  创建 2026-07-23 23:53:23  desktop-attachments
d----  创建 2026-07-30 15:34:02  cache
d----  创建 2026-08-01 10:51:58  plans
-a---  创建 2026-09-21 15:15:37  AGENTS.md
d----  创建 2026-11-05 20:15:04  tools
```

`C:\Users\fei\AppData\Local\hermes` 下 124 个条目里，`LinkType` 非空的只有 `skills` 一个。条目清单见附录 C。

`skills` 第一层，经两条路径各列一次，结果完全相同：

```text
条目总数 99；LinkType 或 ReparsePoint 属性非空的条目 0
文件 6 个：.bundled_manifest .curator_ledger.jsonl .curator_state .usage.json .usage.json.lock .webui-managed-skills.json
点开头的目录 5 个：.archive .archive_dir .curator_backups .hub .locks
普通目录 88 个：其中 71 个直接含 SKILL.md，17 个是不含 SKILL.md 的分类目录
```

【事实】整棵 `.hermes\skills` 目录树共 1741 个条目，内部没有任何链接（GNU `find -type l`，不跟随链接，结果 0）。

AppData 根下的档案目录，各自的 `skills` 是真实目录，里面有符号链接：

```text
.deleted                  skills 条目 13   SymbolicLink 0
ai-u7ed8-u753b-u52a9-u624b  skills 条目 78   SymbolicLink 30
game-assistant-win        skills 条目 21   SymbolicLink 11
```

这 41 个 SymbolicLink（符号链接）的目标都是 `C:\Users\fei\AppData\Local\hermes\skills\<技能名>`。

结论：【事实】`C:\Users\fei\.hermes` 和 `C:\Users\fei\.hermes\skills` 是真实目录；`C:\Users\fei\AppData\Local\hermes\skills` 是指向后者的 junction。重解析点标签 `0xa0000003`（Mount Point）和替代名 `\??\C:\Users\fei\.hermes\skills` 都印证这一点。

### 项 3 三处的技能清单对比

命令（只对真实目录递归；另外对每个 `SKILL.md` 经两条路径各算一次 SHA-256）：

```powershell
Get-ChildItem 'C:\Users\fei\.hermes\skills' -Recurse -Force -Filter SKILL.md |
  ForEach-Object { $_.Directory.FullName.Substring($p.Length) } | Sort-Object
hermes skills list
```

关键输出：

```text
C:\Users\fei\.hermes\skills                 SKILL.md 共 244 个
  直接在 skills 下（深度 1）                  71
  分类目录下（深度 2）                        167   其中 .archive 98、.archive_dir 2、活的分类目录 67
  更深层（深度 ≥ 3）                            6
  合计：活的 144，归档目录里 100
C:\Users\fei\AppData\Local\hermes\skills   未递归（它是 junction，见「不一致的执行方式」第 2 条）
  等价性：经该路径可达的 SKILL.md 244 个，与 .hermes\skills 路径的 SHA-256 逐个相同 244 个，不同 0 个
只在其中一处出现的技能名                     无（两者是同一目录）
hermes skills list                          9 hub-installed, 32 builtin, 94 local — 135 enabled, 0 disabled
```

三个样本的 `SKILL.md` 哈希（同时存在于两个目录和 `hermes skills list`）：

```text
\comfy                两条路径均为 AB8D15DCE9069B10296619ADB7900D0C1E55DB5596044D8C1F4C50C717E210FE
\shared-credentials   两条路径均为 71D82E19C7CEA705D4A5E1EAEB8EB2DAFF31E5D6611A26C934ECF2CCFECD0B96
\weknora-search       两条路径均为 97FE52FA3147E2C6775D1CA69F075701AF95C2346DE362DA3CD82FD68E6AAA9A
```

结论：【事实】两条路径下是同一批文件。完整清单见附录 A，`hermes skills list` 完整输出见附录 B。

### 项 4 Hermes 自己报告的根目录

`hermes version`：未取得输出。返回 `hermes: 'version' is not a 'hermes' command.`，退出码 2。等价命令 `hermes --version`：

```text
Hermes Agent v0.23.3 (2026.9.24) · stable · local caafe5389ae5
Install directory: C:\SoftWare\AI\Hermes
Install method: git
Python: 3.14.9
OpenAI SDK: 2.54.0
Up to date
```

定位解释：【事实】AppData 下没有 `hermes-agent` 目录。启动器 `C:\Users\fei\AppData\Local\hermes\bin\hermes.exe` 内嵌的脚本是：

```text
#!C:\Users\fei\AppData\Local\hermes\tools\python-3.14.9+20261021-win32-x64\python.exe -I
os.environ.pop('PYTHONHOME', None)
os.environ.pop('PYTHONPATH', None)
sys.path.insert(0, 'C:\\SoftWare\\AI\\Hermes')
from hermes_constants import get_default_hermes_root
os.environ['HERMES_HOME'] = os.environ.get('HERMES_HOME') or str(get_default_hermes_root())
import hermes_bootstrap
from hermes_cli.main import main
```

所以实际使用的 Python 是 `tools\python-3.14.9+20261021-win32-x64\python.exe`，源码是 `C:\SoftWare\AI\Hermes`。

命令（工作目录 `C:\SoftWare\AI\Hermes`）：

```powershell
C:\Users\fei\AppData\Local\hermes\tools\python-3.14.9+20261021-win32-x64\python.exe -B -c "import hermes_constants as h; print(h.get_hermes_home()); print(h.get_skills_dir())"
```

输出（另一个启动器指向的 `python-3.14.7+20260901` 结果相同）：

```text
module file: C:\SoftWare\AI\Hermes\hermes_constants.py
C:\Users\fei\AppData\Local\hermes
C:\Users\fei\AppData\Local\hermes\skills
```

结论：【事实】Hermes 自己报告的根目录是 `C:\Users\fei\AppData\Local\hermes`，技能目录是 `C:\Users\fei\AppData\Local\hermes\skills`。旁证：`hermes --help` 把 `--ignore-user-config` 说明写成 `Ignore ~/AppData/Local/hermes/config.yaml`。

### 项 5 Hermes 配置里的技能段

命令：对 `C:\Users\fei\AppData\Local\hermes\config.yaml`（204 行）和三个 `profiles\<档案名>\config.yaml` 各执行一次“只打印顶层 `skills:` 段”的脚本。

输出：

```text
C:\Users\fei\AppData\Local\hermes\config.yaml
  L151: skills:
  L152:   disabled:
  L153:     - claude-code
  L154:     - codex
  L155:     - opencode
  L156:     - yuanbao
profiles\.deleted\config.yaml（58 行）                      无顶层 skills: 键
profiles\ai-u7ed8-u753b-u52a9-u624b\config.yaml（27 行）   无顶层 skills: 键
profiles\game-assistant-win\config.yaml（61 行）           无顶层 skills: 键
```

结论：【事实】配置里没有 `skills.external_dirs`，也没有 `skills.create_dir`；`skills:` 段只有 4 个 `disabled` 项。源码默认值同样是空列表（`hermes_cli/config_defaults.py:1399`：`"external_dirs": []`）。假设 B 不成立。

### 项 6 第二份 Hermes

命令：

```powershell
Get-ChildItem 'C:\Software\AI\Hermes' -Force | Select-Object Mode, CreationTime, Name
Get-Content 'C:\Software\AI\Hermes\bin\hermes.cmd'
Get-Command hermes -All | Select-Object Source
[Environment]::GetEnvironmentVariable('Path','User') -split ';' | Select-String -Pattern 'hermes'
[Environment]::GetEnvironmentVariable('Path','Machine') -split ';' | Select-String -Pattern 'hermes'
```

`C:\SoftWare\AI\Hermes`：真实目录，创建于 2026-09-06 19:44:32，是 hermes-agent 的 Git 检出（含 `.git`、`venv`、`bin`、`apps`、`hermes_cli` 等），工作区干净。`bin\hermes.cmd` 全文：

```bat
@echo off
set "HERMES_HOME=C:\Users\fei\AppData\Local\hermes"
"C:\SoftWare\AI\Hermes\venv\Scripts\hermes.exe" %*
```

PATH：

```text
用户级 PATH  [0] C:\Users\fei\AppData\Local\hermes\bin
             [1] C:\SoftWare\AI\Hermes\bin
机器级 PATH  没有 hermes 相关条目
```

`C:\SoftWare\AI\Hermes\hermes_constants.py` 的相关写法（原文）：

```python
def get_hermes_home() -> Path:
    """Hermes home: context-local override → ``HERMES_HOME`` env var → platform default."""
    override = get_hermes_home_override()
    if override:
        return _expand_hermes_home(override)
    if not os.environ.get("HERMES_HOME", "").strip():
        _warn_profile_fallback_once()
    return get_process_hermes_home()

def _platform_default_hermes_home(environ: Mapping[str, str], user_home: Callable[[], Path]) -> Path:
    """The platform default that *environ* names, with the literal data-directory suffix."""
    suffix = environ.get("HERMES_DATA_DIR_SUFFIX", "")
    if sys.platform == "win32":
        local_appdata = environ.get("LOCALAPPDATA", "").strip()
        base = Path(local_appdata) if local_appdata else user_home() / "AppData" / "Local"
        return base / ("hermes" + suffix)
    return user_home() / (".hermes" + suffix)

def get_skills_dir() -> Path:
    """Return the path to the skills directory under HERMES_HOME."""
    return get_hermes_home() / "skills"
```

行号：`get_hermes_home` 在 207–214，`_platform_default_hermes_home` 在 70–77，`get_skills_dir` 在 1374–1376。规则与背景描述一致：先看 `HERMES_HOME`，Windows 上默认 `%LOCALAPPDATA%\hermes`。

三个入口各排在前面的那一份（都从同一个 PATH 环境启动）：

```text
cmd.exe        hermes.exe → C:\Users\fei\AppData\Local\hermes\bin\hermes.exe
               hermes.cmd → C:\SoftWare\AI\Hermes\bin\hermes.cmd
PowerShell 5.1 C:\Users\fei\AppData\Local\hermes\bin\hermes.exe
PowerShell 7   C:\Users\fei\AppData\Local\hermes\bin\hermes.exe
Git Bash       /c/Users/fei/AppData/Local/hermes/bin/hermes
where.exe hermes（与你看到的三行相同）
               C:\Users\fei\AppData\Local\hermes\bin\hermes.exe
               C:\SoftWare\AI\Hermes\bin\hermes.cmd
               C:\SoftWare\AI\Hermes\bin\hermes.exe
```

三个入口运行的是同一份代码：

| 入口 | 使用的 Python | 源码 | `HERMES_HOME` |
|---|---|---|---|
| `AppData\Local\hermes\bin\hermes.exe` | `tools\python-3.14.9+20261021-win32-x64` | `C:\SoftWare\AI\Hermes`（启动器插入 `sys.path`） | 已设置则沿用，否则取平台默认 |
| `C:\SoftWare\AI\Hermes\bin\hermes.exe` | `tools\python-3.14.7+20260901-win32-x64` | 同上 | 同上 |
| `C:\SoftWare\AI\Hermes\bin\hermes.cmd` | `C:\SoftWare\AI\Hermes\venv` | 同上 | 脚本内写死为 AppData |

常驻服务的启动脚本也都写死 `HERMES_HOME=C:\Users\fei\AppData\Local\hermes`：`AppData\Local\hermes\gateway-service\Hermes_Gateway.vbs`、同目录的 `Hermes_Gateway.cmd`、`C:\SoftWare\AI\Hermes\bin\Hermes_Gateway.vbs`。

正在运行的进程：Hermes 桌面程序 `C:\SoftWare\AI\Hermes\apps\desktop\release\win-unpacked\Hermes.exe`（5 个进程），对应用户级变量 `HERMES_DESKTOP_HERMES_ROOT=C:\SoftWare\AI\Hermes`。

结论：【事实】`hermes.cmd` 把 `HERMES_HOME` 设成 AppData，没有指向别的根目录。假设 C 的前提“它的根目录是 `.hermes`”不成立：本机只有一份 Hermes 代码，所有入口的根目录都是 AppData。

### 项 7 Skill Manager 在本机看到的东西

```text
where.exe skill-manager                              信息: 用提供的模式无法找到文件
$env:LOCALAPPDATA\SkillManager                       logs  upstream-cache  host.lock  host.lock.meta
                                                     skill-manager.db  skill-manager.db-shm  skill-manager.db-wal
```

这个目录只是状态目录。CLI 的位置来自开始菜单快捷方式的目标和正在运行的进程：`C:\SoftWare\AI\Skill Manager\skill-manager-desktop.exe`，同目录有 `skill-manager.exe`。

命令（全部用绝对路径调用）：

```powershell
& 'C:\SoftWare\AI\Skill Manager\skill-manager.exe' --version
& 'C:\SoftWare\AI\Skill Manager\skill-manager.exe' agent detect --json
& 'C:\SoftWare\AI\Skill Manager\skill-manager.exe' hermes profiles --json
& 'C:\SoftWare\AI\Skill Manager\skill-manager.exe' agent local-skills hermes --json
& 'C:\SoftWare\AI\Skill Manager\skill-manager.exe' agent local-skills hermes:default --json
& 'C:\SoftWare\AI\Skill Manager\skill-manager.exe' deploy status --json
```

版本：`skill-manager 0.1.14`。

`agent detect` 中 `key` 为 `hermes` 的项：

```json
{
  "detected": true,
  "display_name": "Hermes Agent",
  "domain": "lobster",
  "enabled": true,
  "instructions_target": "C:\\Users\\fei\\.hermes\\AGENTS.md",
  "key": "hermes",
  "skills_dir": "C:\\Users\\fei\\.hermes/skills",
  "skills_dir_custom": false,
  "skills_dir_default": "C:\\Users\\fei\\.hermes/skills"
}
```

`hermes profiles`：根目录 `C:\Users\fei\AppData\Local\hermes`。完整输出见附录 D。

两个视角（同一个目录）：

| | `hermes`（Agent 检测链） | `hermes:default`（Hermes 档案链） |
|---|---|---|
| 部署目标 | `agent:hermes` | `hermes:default` |
| 条目路径的上级目录 | `C:\Users\fei\.hermes\skills` | `C:\Users\fei\AppData\Local\hermes\skills` |
| 技能总数 | 71 | 71 |
| 受管理 | 60（`managed` 55 + `paused_local_change` 5） | 6（`managed` 5 + `paused_local_change` 1） |
| 未受管 `local` | 11 | 65 |
| 只在这个视角出现的名字 | 0 | 0 |

部署记录共 78 条：

| 目标 | 条数 | 状态 |
|---|---|---|
| `agent:hermes` | 60 | ok 55，`paused_local_change` 5 |
| `hermes:default` | 6 | ok 5，`paused_local_change` 1 |
| `shared` | 12 | ok 12 |

`hermes:default` 受管理的 6 个：cross-bot-handoff、ego-browser、game-file-editing、game-mod-research、skill-manager-hermes（暂停）、steam-workshop-management。绝大多数记录的 `synced_at` 是 `2026-11-24T03:11:47+00:00`（本地 11:11:47）。

结论：【事实】背景里的“68 个技能、57 个受管理”是之前的数字，现在是 71 和 60。两条解析链给出的目录字符串不同，名单完全重合。

### 项 8 Hermes 实际加载过哪些路径

本项的首次统计先于任何 `hermes` 命令执行。更正后的统计（见「与任务书不一致的执行方式」第 7 条）在那之后重做；期间我的 `hermes` 命令只向 `agent.log` 追加了 32 行插件发现日志，不含技能路径，不影响下面的计数。日志目录 `C:\Users\fei\AppData\Local\hermes\logs` 存在，首次统计时最新的 5 个文件：

```text
dashboard-auth.log  2037303  2026/11/24 11:23:57
errors.log           538190  2026/11/24 10:39:07
agent.log            882065  2026/11/24 10:39:07
desktop.log         9455087  2026/11/24 10:38:59
gateway.log          154274  2026/11/24 1:56:30
```

命中数（`logs` 下全部文件，含轮转文件和子目录；`\` 与 `/` 都算；匹配规则先用构造字符串自测通过）：

| 路径形式 | 命中行数 | 分布 |
|---|---|---|
| `.hermes` + 分隔符 + `skills` | 24 | `curator\*\REPORT.md` 18，`gateway-stdio.log` 4，`agent.log` 1，`errors.log.2` 1 |
| `AppData` + 分隔符 + `Local` + 分隔符 + `hermes` + 分隔符 + `skills` | 20 | `errors.log` 10，`agent.log.1` 6，`agent.log` 2，`agent.log.3` 2 |
| `profiles\<档案名>\skills\` | 4 | `gateway-stdio.log` 4 |

按任务书原命令的范围（只有顶层的 `*.log`，只算 `\`）：第一种 0 行，第二种 12 行（`agent.log` 2 + `errors.log` 10）。

摘录。第二种形式的 20 行全部是同一类告警，出自 Hermes 自己的目录权限模块：5 个时刻（2026-11-10 一个，11-17 三个，11-19 一个）各 2 行，在 `agent.log` 系列和 `errors.log` 各记一遍：

```text
2026-11-19 06:06:38,245 WARNING hermes_dir_acl: Not granting the current user access to C:\Users\fei\AppData\Local\hermes\skills while elevated (junction, symlink or other reparse point): an elevated grant never follows a junction or link out of the Hermes home. If this is your own link, point HERMES_HOME (or the link) at the real directory.
```

第一种形式的 24 行都不是加载记录：18 行是 curator 报告里的固定文字 `~/.hermes/skills/.archive/`；4 行是安全告警，其中 `~/.hermes/skills/` 是源码里写死的字符串（`tools/skills_tool.py:626`）；1 行是 `agent.log` 里一条用户消息，引用了 `C:/Users/fei/.hermes/skills/shared-credentials/scripts/` 下的脚本；1 行是 `errors.log.2` 里一条被拦截的命令 `cd "$HOME/.hermes/skills"`。第三种形式的 4 行是具名档案的技能被加载时的告警，例如：

```text
2026-11-23 03:04:54,423 WARNING tools.skills_tool: Skill security warning for 'steam-workshop-management': skill file is outside the trusted skills directory (~/.hermes/skills/): C:\Users\fei\AppData\Local\hermes\profiles\game-assistant-win\skills\steam-workshop-management\SKILL.md
```

结论：【事实】日志里没有“某技能从某路径加载”的记录，Hermes 源码只在失败时才打这类日志。【事实】日志能直接证明两点：Hermes 的运行目录在 AppData 下；Hermes 自己把 `C:\Users\fei\AppData\Local\hermes\skills` 识别为 junction。【推断】实际读取的技能目录由项 4 的 `get_skills_dir()` 输出和项 10 的 `hermes skills list` 结果共同确定，不是由日志确定。

### 项 9 `C:\Users\fei\.hermes` 的来历

创建时间 2026-07-23 23:53:23。里面的条目只有 6 个：`skills`、`desktop-attachments`、`cache`、`plans`、`AGENTS.md`、`tools`（时间见项 2）。Hermes 自己的文件一个都没有：

```text
                  .hermes 下    AppData\Local\hermes 下
config.yaml       否            是
state.db          否            是
sessions          否            是
logs              否            是
hermes-agent      否            （代码在 C:\SoftWare\AI\Hermes）
.env / auth.json  否            是
SOUL.md           否            是
profiles          否            是
memories          否            是
```

引用它的东西：

```text
schtasks /query /fo LIST /v | findstr /i "hermes"
  \Hermes_Gateway        wscript.exe //B //Nologo "C:\Users\fei\AppData\Local\hermes\gateway-service\Hermes_Gateway.vbs"
  \Hermes_Serve_Remote   C:\SoftWare\AI\Hermes\venv\Scripts\hermes.exe serve --host 192.168.200.16 --port 9119 --skip-build
                         Start In: C:\Users\fei\AppData\Local\hermes
  \Hermes_Serve_Watchdog wscript.exe //nologo "C:\Users\fei\AppData\Local\hermes\scripts\hermes-serve-watchdog.vbs"
Win32_Service（PathName、Name、DisplayName 含 hermes）   无
```

三个计划任务都不引用 `C:\Users\fei\.hermes`。【事实】在本次检查的范围内（计划任务、服务、各启动脚本、`hermes skills list` 的来源），引用它的只有 Skill Manager 的 Agent 检测链（`skills_dir` 与 `instructions_target`）。

junction 的创建者：未能确认。已知线索：

- 【事实】创建于 2026-09-06 19:38:41，与 AppData 根下 `backups` 目录同一秒；AppData 根下的大部分子目录创建于同一分钟的 19:37:51。
- 【事实】重解析点的 Print Name 长度为 0。
- 【事实】Hermes 检出目录里，会创建 junction 的非测试代码只有三处：`hermes_cli/profiles.py:1217`（克隆档案时保留原有 junction）、`scripts/bundles/desktop_toolchain.py:155`（给缓存目录建短路径）、`scripts/update-test/hermes-update-rehearsal.ps1:256`（更新演练）。没有任何一处会生成 `<根目录>\skills` 指向 `~\.hermes\skills`；也没有把 `~\.hermes` 迁到 AppData 的代码。
- 【事实】本机 Skill Manager 安装目录创建于 2026-10-17 15:08:50，晚于 junction。【推断】junction 不是 Skill Manager 创建的。
- 【事实】`logs\bootstrap-installer.log` 显示 2026-07-23 22:01:12（本地）Hermes 安装器启动，与 AppData 根目录的创建时间相同；安装器随后因网络错误失败。【推断】AppData 根目录是安装器创建的。

历史记录（ZCode 项目记忆，不是本次实测）：`C:\Users\fei\.zcode\cli\memories\projects\skillmanager-657b82a8a7a85e28\memory\` 下的 `hermes-install-layout.md` 记载本机 Hermes 由开发 fork `F:\workspace\fork\github--NousResearch--hermes-agent` 和安装目录 `C:\SoftWare\AI\Hermes` 组成（fork 目录本次确认存在）；这些笔记没有提到 junction。

### 项 10 逐个核对受管理的技能

从 `agent:hermes` 的部署记录里按 CLI 输出顺序取前 10 个：

| # | 技能 | 部署状态 | 文件在 `.hermes\skills` 下 | 文件在 `AppData\Local\hermes\skills` 下 | 出现在 `hermes skills list` |
|---|---|---|---|---|---|
| 1 | aws-lightsail-vps | ok | 是 | 是 | 是 |
| 2 | clash-verge-local-rules | ok | 是 | 是 | 是 |
| 3 | clash-verge-rev-config | ok | 是 | 是 | 是 |
| 4 | cloud-vps-management | ok | 是 | 是 | 是 |
| 5 | comfy | ok | 是 | 是 | 是 |
| 6 | comfy-agent-permissions | ok | 是 | 是 | 是 |
| 7 | comfy-build | ok | 是 | 是 | 是 |
| 8 | comfy-build-authoring | ok | 是 | 是 | 是 |
| 9 | comfy-build-failures | ok | 是 | 是 | 是 |
| 10 | comfy-build-pins | ok | 是 | 是 | 是 |

全部记录的汇总：

```text
agent:hermes    60 条：在 .hermes\skills 下 60；在 AppData\Local\hermes\skills 下 60；在 hermes skills list 里 60
hermes:default   6 条：6；6；6
“Skill Manager 记为已部署，但 hermes skills list 里没有”的：0 个
```

`hermes skills list` 的表格会把超过 16 个字符的名字截成 15 个字符加省略号，所以“是否出现”是按第一列的显示文本匹配的（用目录名或 `SKILL.md` 的 frontmatter `name`）。

结论：【事实】没有例外。假设 D 不成立。

### 只读约束核对

以 2026-11-24 12:01:08（本地）为界，在此之前我还没有运行任何 `hermes` 或 `skill-manager` 命令。此后被改动的文件：

| 位置 | 改动的文件 | 归属 |
|---|---|---|
| `C:\Users\fei\.hermes` | 无 | — |
| `C:\SoftWare\AI\Hermes` | 3 个 `.pyc`（12:10:28）：`tools\__pycache__\skills_hub_models.cpython-314.pyc`、`tools\__pycache__\skills_hub.cpython-314.pyc`、`hermes_cli\__pycache__\skills_hub.cpython-314.pyc` | 事实：时间与我运行 `hermes skills list` 吻合，模块名也与该命令相符；被 `.gitignore` 忽略，`git status --porcelain` 仍为 0 行，HEAD 未变。推断：由该命令产生（启动器运行 Python 时没有禁用字节码缓存） |
| `AppData\Local\hermes\logs\agent.log` | 追加 32 行 INFO（12:07:26），30 行是插件发现记录 | 事实：时间与我运行 `hermes --version` / `--help` 吻合。推断：由这些命令产生 |
| `AppData\Local\hermes` 其余 | 22 个文件，如 `state.db`、`gateway_state.json`、`cron\ticker_*`、`cache\model_catalog.json` | 推断：多为常驻的 gateway、serve、桌面进程的心跳和状态；`cache\` 下 3 个文件的刷新时间与我的 `hermes skills list` 接近，归属见 §4 第 8 条 |
| `%LOCALAPPDATA%\SkillManager` | `logs\skill-manager.log`、`skill-manager.db-wal`（12:12:05）；`upstream-cache\<哈希>\.git` 6 个目录（12:11:52–12:12:05） | 推断：日志和 WAL（预写日志）来自我的 CLI 调用；上游缓存的时间符合桌面端每 60 分钟一次的自动检查，不是 CLI 命令所致 |

`.env`、`auth.json` 没有读取；`config.yaml` 只打印了 `skills:` 段。

### 回执位置

【事实】`F:\workspace\SkillManager` 不存在。【事实】在 `C:\SoftWare\AI`、`C:\Users\fei\source`、`Documents`、`Desktop`、`Downloads`、`E:\个人项目`、`E:\联合工程工作区`、`F:\workspace`、`H:\AI`、`D:\svn` 十个位置做了深度 4 以内的搜索，按目录名、`specs\002-skill-management`、Tauri 标识 `com.fei.skillmanager` 三种特征匹配，只命中安装目录 `C:\SoftWare\AI\Skill Manager`（不是 Git 仓库）和 `F:\workspace\SkillManagerVault`（Git 仓库，是技能库，没有 `docs\tasks`）。历史记录（ZCode 项目记忆 `skillmanager-local-repo-removed.md`）称该仓库已于 2026-11-08 删除，编码转移到其他机器。因此写到桌面。

## 4. 未能确认的项

1. junction 由谁、用什么方式、为什么创建（手工命令、脚本，还是某个旧版本的工具）。
2. `.hermes` 下 `desktop-attachments`、`cache`、`plans`、`tools` 四个目录的来历。`.hermes\skills` 的创建时间（2026-07-23 21:46:23）早于 `.hermes` 目录本身（23:53:23），说明目录曾被移动或重建，具体过程不明。
3. Hermes 运行时逐个技能的加载路径。日志不记录，只能由 `get_skills_dir()` 和 `hermes skills list` 推出。
4. Skill Manager 桌面进程实际拿到的环境变量。CLI 是从我的 shell 启动的；桌面进程按用户级变量推断相同，没有直接读取它的进程环境。
5. `.hermes\AGENTS.md` 里的指令 Hermes 是否真的读不到（§1 的附带现象，只核对了文件存在与否）。
6. 本机是否还有 SkillManager 项目仓库的其他副本。Google Drive 挂载盘（I:、J:）没有搜索。
7. 项 10 的匹配用的是截断后的显示名，没有逐个用完整名字核对。
8. 「只读约束核对」里 `cache\` 下 3 个文件（`model_catalog.json`、`openrouter_curated_catalog.json`、`reasoning_caps.json`）是否由我运行的 `hermes skills list` 刷新，只是时间吻合。

## 5. 需要用户当场操作才能确认的项

1. 当时怎样验证“技能能用”：在哪个入口（桌面程序、CLI、还是消息网关）、哪个档案（default 还是具名档案）、调用了哪个技能。
2. 2026-09-06 19:38 前后，是否手工或用脚本迁移过 Hermes 目录，是否执行过创建 junction 的命令（`mklink /J`、`New-Item -ItemType Junction`、Node 的 `fs.symlinkSync(..., 'junction')` 等）。
3. 在 Skill Manager 的「Hermes Agent」页确认当前显示的目录和数量。CLI 报告的是 `C:\Users\fei\.hermes\skills`、71 个、60 个受管理。
4. 要直接证明 Hermes 对 junction 的依赖，需要对照实验：在一台没有这个 junction 的机器上用 `agent:hermes` 部署一个技能，再看 `hermes skills list`。不建议在本机删除 junction 来验证。

## 6. 附录

### A. 项 3 完整技能清单

`.hermes\skills` 下 244 个 `SKILL.md` 所在目录的相对路径。

深度 1，71 个：

```text
aws-lightsail-vps, clash-verge-local-rules, clash-verge-rev-config, cloud-vps-management, comfy,
comfy-agent-permissions, comfy-build, comfy-build-authoring, comfy-build-failures, comfy-build-pins,
comfy-cli, comfy-custom-nodes, comfy-custom-nodes-api-schema, comfy-custom-nodes-dependencies,
comfy-custom-nodes-frontend, comfy-custom-nodes-invocation, comfy-custom-nodes-migration,
comfy-custom-nodes-packaging, comfy-custom-nodes-search, comfy-custom-nodes-troubleshooting,
comfy-custom-nodes-validation, comfy-debug, comfy-deploy, comfy-deploy-failures, comfy-director,
comfy-relay, comfyui-management, credential-backends, credential-intake, credential-onboarding,
cross-bot-handoff, docker-management, docker-storage-management, ego-browser, frp-tunnel-management,
game-file-editing, game-mod-research, gitea-management, headscale-stun-diagnosis,
headscale-tailnet-operations, headscale-troubleshooting, hermes-desktop-plugins, hermes-memory,
hermes-themes, home-lab-operations, huorong-antivirus, jellyfin-management, linux-headless-install,
nas-docker-deployment, outline-manager, reality-proxy-deployment, selfhosted-soft-delete-recovery,
shared-credentials, skill-creator, skill-manager-hermes, skill-manager-maintenance, skill-vault-manager,
steam-workshop-management, telegram-forwarder-management, vaultwarden-management, vps-bootstrap-hardening,
weknora-manager, weknora-opensource-kb, weknora-search, windows-autostart,
windows-context-menu-management, windows-desktop-troubleshooting, windows-directory-migration,
windows-file-forensics, windows-folder-display-name, windows-local-ops
```

深度 2，分类目录下 67 个：

```text
apple/apple-notes, apple/apple-reminders, apple/findmy, apple/imessage,
autonomous-ai-agents/computer-use, autonomous-ai-agents/hermes-agent,
autonomous-ai-agents/hermes-desktop-close-to-tray, autonomous-ai-agents/merge-reconciler,
creative/architecture-diagram, creative/ascii-art, creative/ascii-video, creative/baoyu-infographic,
creative/claude-design, creative/comfyui, creative/design-md, creative/excalidraw, creative/humanizer,
creative/manim-video, creative/p5js, creative/popular-web-designs, creative/pretext, creative/sketch,
creative/songwriting-and-ai-music, creative/touchdesigner-mcp, data-science/jupyter-live-kernel,
devops/sdlc-review, email/email-inbox-triage, email/himalaya, media/gif-search, media/heartmula,
media/songsee, media/youtube-content, mlops/huggingface-hub, note-taking/obsidian,
productivity/microsoft-office, productivity/nano-pdf, productivity/ocr-and-documents,
productivity/pdf, productivity/petdex, productivity/session-librarian, productivity/tui-widgets,
research/arxiv, research/blogwatcher, research/competitor-news-monitor, research/grounded-citations,
research/llm-wiki, research/polymarket, research/research-paper-writing, research/rss-feeds,
smart-home/openhue, social-media/reddit-reading, social-media/xurl, software-development/dogfood,
software-development/github, software-development/hermes-agent-skill-authoring,
software-development/inspecting-hermes-desktop-dom, software-development/n8n-workflow-pitfalls,
software-development/node-inspect-debugger, software-development/plan, software-development/python-debugpy,
software-development/requesting-code-review, software-development/simplify-code,
software-development/spike, software-development/systematic-debugging,
software-development/test-driven-development, web/blocked-page-recovery, windows/archive-extraction
```

深度 3 及更深，6 个：

```text
mlops/evaluation/evaluating-llms-harness, mlops/evaluation/weights-and-biases, mlops/inference/llama-cpp,
mlops/inference/serving-llms-vllm, mlops/models/audiocraft, mlops/models/segment-anything
```

归档目录里，100 个（`.archive_dir` 2 个，`.archive` 98 个）：

```text
.archive_dir/ad-image-finder, .archive_dir/using-n8n-skills-official-retired, .archive/aws-lightsail-vps,
.archive/baidu-drive, .archive/baidu-netdisk, .archive/batch-cloud-transfer, .archive/browser-cdp-login,
.archive/chatgpt-relay-orchestration, .archive/chatgpt-shared-chat-extraction, .archive/chatgpt-shared-links,
.archive/chatgpt-web-translation, .archive/chatgpt-web-translation-system, .archive/clash-verge-rev-config,
.archive/claude-code-custom-api, .archive/claude-code-providers, .archive/claude-code-third-party-apis,
.archive/coding-agent-backends, .archive/comfyui-management, .archive/community-mcp-taxonomy,
.archive/deepwiki-archive, .archive/docker-service-restoration, .archive/docker-storage-management,
.archive/document-library-reorganization, .archive/documentation-site-acquisition,
.archive/frp-nginx-deployment, .archive/frp-tunnel-deployment, .archive/frp-tunnel-management,
.archive/gitea-management, .archive/github-repo-collection, .archive/github-stars-library,
.archive/headscale-stun-diagnosis, .archive/headscale-tailnet-operations, .archive/headscale-troubleshooting,
.archive/hermes-auto-resume, .archive/hermes-capability-audit, .archive/hermes-gateway-platforms,
.archive/hermes-messaging-platforms, .archive/hermes-profile-management, .archive/hermes-profile-operations,
.archive/hermes-skill-recovery, .archive/huorong-antivirus, .archive/image-dedup,
.archive/image-deduplication, .archive/image-similarity-search, .archive/knowledge-base-git-publishing,
.archive/kvm-vm-provisioning, .archive/library-component-index, .archive/linux-headless-install,
.archive/linux-installer-acceptance-testing, .archive/local-model-serving, .archive/mcp-server-verification,
.archive/media-collection-cleanup, .archive/media-vault-cross-link, .archive/n8n-capability-architecture,
.archive/n8n-capability-curation, .archive/n8n-capability-ecosystem, .archive/n8n-deployment,
.archive/n8n-operation-recipes, .archive/n8n-workflow-api-ops, .archive/nas-docker-deployment,
.archive/obsidian-advanced, .archive/online-video-summary, .archive/open-source-library-curation,
.archive/opencode-go-api, .archive/opencode-sdk-orchestration, .archive/opencode-server-control,
.archive/pi-agent-orchestration, .archive/pi-coding-agent, .archive/pi-sdk-orchestration,
.archive/quark-cloud-drive, .archive/quark-netdisk, .archive/reality-proxy-deployment,
.archive/recipe-collection, .archive/research-archive-governance, .archive/resource-classification-audit,
.archive/resource-library-audit, .archive/resource-library-management,
.archive/ros2-cross-machine-acceptance, .archive/ros2-dds-interop, .archive/sillytavern,
.archive/sillytavern-management, .archive/skill-library-diagnostics, .archive/survey-agent-libraries,
.archive/telegram-forwarder-management, .archive/vaultwarden-management, .archive/video-subtitle-to-doc,
.archive/vps-bootstrap-hardening, .archive/webchat-cdp-adapter, .archive/windows-autostart-scripts,
.archive/windows-autostart-service, .archive/windows-autostart-services, .archive/windows-context-menu,
.archive/windows-context-menu-management, .archive/windows-desktop-troubleshooting,
.archive/windows-directory-migration, .archive/windows-file-forensics, .archive/windows-git-pitfalls,
.archive/windows-isolated-build, .archive/windows-local-ops, .archive/windows-service-autostart
```

### B. `hermes skills list` 完整输出

```text
                               Installed Skills                                
┌──────────────────┬──────────────────┬──────────┬──────────┬─────────────────┐
│ Name             │ Category         │ Source   │ Trust    │ Status          │
├──────────────────┼──────────────────┼──────────┼──────────┼─────────────────┤
│ aws-lightsail-v… │                  │ local    │ local    │ enabled         │
│ clash-verge-loc… │                  │ local    │ local    │ enabled         │
│ clash-verge-rev… │                  │ local    │ local    │ enabled         │
│ cloud-vps-manag… │                  │ local    │ local    │ enabled         │
│ comfy            │                  │ local    │ local    │ enabled         │
│ comfy-agent-per… │                  │ local    │ local    │ enabled         │
│ comfy-build      │                  │ local    │ local    │ enabled         │
│ comfy-build-aut… │                  │ local    │ local    │ enabled         │
│ comfy-build-fai… │                  │ local    │ local    │ enabled         │
│ comfy-build-pins │                  │ local    │ local    │ enabled         │
│ comfy-cli        │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-custom-no… │                  │ local    │ local    │ enabled         │
│ comfy-debug      │                  │ local    │ local    │ enabled         │
│ comfy-deploy     │                  │ local    │ local    │ enabled         │
│ comfy-deploy-fa… │                  │ local    │ local    │ enabled         │
│ comfy-director   │                  │ local    │ local    │ enabled         │
│ comfy-relay      │                  │ local    │ local    │ enabled         │
│ comfyui-managem… │                  │ local    │ local    │ enabled         │
│ credential-back… │                  │ local    │ local    │ enabled         │
│ credential-inta… │                  │ local    │ local    │ enabled         │
│ credential-onbo… │                  │ local    │ local    │ enabled         │
│ cross-bot-hando… │                  │ local    │ local    │ enabled         │
│ docker-manageme… │                  │ local    │ local    │ enabled         │
│ docker-storage-… │                  │ local    │ local    │ enabled         │
│ ego-browser      │                  │ local    │ local    │ enabled         │
│ frp-tunnel-mana… │                  │ local    │ local    │ enabled         │
│ game-file-editi… │                  │ local    │ local    │ enabled         │
│ game-mod-resear… │                  │ local    │ local    │ enabled         │
│ gitea-management │                  │ local    │ local    │ enabled         │
│ headscale-stun-… │                  │ local    │ local    │ enabled         │
│ headscale-tailn… │                  │ local    │ local    │ enabled         │
│ headscale-troub… │                  │ local    │ local    │ enabled         │
│ hermes-desktop-… │                  │ local    │ local    │ enabled         │
│ hermes-memory    │                  │ local    │ local    │ enabled         │
│ hermes-themes    │                  │ local    │ local    │ enabled         │
│ home-lab-operat… │                  │ local    │ local    │ enabled         │
│ huorong-antivir… │                  │ local    │ local    │ enabled         │
│ jellyfin-manage… │                  │ local    │ local    │ enabled         │
│ linux-headless-… │                  │ local    │ local    │ enabled         │
│ nas-docker-depl… │                  │ local    │ local    │ enabled         │
│ outline-manager  │                  │ local    │ local    │ enabled         │
│ reality-proxy-d… │                  │ local    │ local    │ enabled         │
│ selfhosted-soft… │                  │ local    │ local    │ enabled         │
│ shared-credenti… │                  │ local    │ local    │ enabled         │
│ skill-creator    │                  │ local    │ local    │ enabled         │
│ skill-manager-h… │                  │ local    │ local    │ enabled         │
│ skill-manager-m… │                  │ local    │ local    │ enabled         │
│ skill-vault-man… │                  │ local    │ local    │ enabled         │
│ steam-workshop-… │                  │ local    │ local    │ enabled         │
│ telegram-forwar… │                  │ local    │ local    │ enabled         │
│ vaultwarden-man… │                  │ local    │ local    │ enabled         │
│ vps-bootstrap-h… │                  │ local    │ local    │ enabled         │
│ weknora-manager  │                  │ local    │ local    │ enabled         │
│ weknora-opensou… │                  │ local    │ local    │ enabled         │
│ weknora-search   │                  │ local    │ local    │ enabled         │
│ windows-autosta… │                  │ local    │ local    │ enabled         │
│ windows-context… │                  │ local    │ local    │ enabled         │
│ windows-desktop… │                  │ local    │ local    │ enabled         │
│ windows-directo… │                  │ local    │ local    │ enabled         │
│ windows-file-fo… │                  │ local    │ local    │ enabled         │
│ windows-folder-… │                  │ local    │ local    │ enabled         │
│ windows-local-o… │                  │ local    │ local    │ enabled         │
│ ad-image-finder  │ .archive_dir     │ local    │ local    │ enabled         │
│ using-n8n-skill… │ .archive_dir     │ local    │ local    │ enabled         │
│ computer-use     │ autonomous-ai-a… │ builtin  │ builtin  │ enabled         │
│ hermes-agent     │ autonomous-ai-a… │ builtin  │ builtin  │ enabled         │
│ hermes-desktop-… │ autonomous-ai-a… │ local    │ local    │ enabled         │
│ merge-reconciler │ autonomous-ai-a… │ local    │ local    │ enabled         │
│ architecture-di… │ creative         │ builtin  │ builtin  │ enabled         │
│ ascii-art        │ creative         │ local    │ local    │ enabled         │
│ ascii-video      │ creative         │ builtin  │ builtin  │ enabled         │
│ baoyu-infograph… │ creative         │ builtin  │ builtin  │ enabled         │
│ claude-design    │ creative         │ builtin  │ builtin  │ enabled         │
│ comfyui          │ creative         │ local    │ local    │ enabled         │
│ design-md        │ creative         │ builtin  │ builtin  │ enabled         │
│ excalidraw       │ creative         │ local    │ local    │ enabled         │
│ humanizer        │ creative         │ builtin  │ builtin  │ enabled         │
│ manim-video      │ creative         │ builtin  │ builtin  │ enabled         │
│ p5js             │ creative         │ builtin  │ builtin  │ enabled         │
│ popular-web-des… │ creative         │ builtin  │ builtin  │ enabled         │
│ pretext          │ creative         │ local    │ local    │ enabled         │
│ sketch           │ creative         │ local    │ local    │ enabled         │
│ songwriting-and… │ creative         │ builtin  │ builtin  │ enabled         │
│ touchdesigner-m… │ creative         │ local    │ local    │ enabled         │
│ jupyter-live-ke… │ data-science     │ local    │ local    │ enabled         │
│ email-inbox-tri… │ email            │ builtin  │ builtin  │ enabled         │
│ himalaya         │ email            │ builtin  │ builtin  │ enabled         │
│ gif-search       │ media            │ builtin  │ builtin  │ enabled         │
│ heartmula        │ media            │ local    │ local    │ enabled         │
│ songsee          │ media            │ builtin  │ builtin  │ enabled         │
│ youtube-content  │ media            │ builtin  │ builtin  │ enabled         │
│ huggingface-hub  │ mlops            │ official │ official │ enabled         │
│ llama-cpp        │ mlops            │ official │ official │ enabled         │
│ segment-anythin… │ mlops            │ local    │ local    │ enabled         │
│ weights-and-bia… │ mlops            │ official │ official │ enabled         │
│ obsidian         │ note-taking      │ builtin  │ builtin  │ enabled         │
│ microsoft-office │ productivity     │ builtin  │ builtin  │ enabled         │
│ nano-pdf         │ productivity     │ local    │ local    │ enabled         │
│ ocr-and-documen… │ productivity     │ local    │ local    │ enabled         │
│ pdf              │ productivity     │ builtin  │ builtin  │ enabled         │
│ petdex           │ productivity     │ local    │ local    │ enabled         │
│ session-librari… │ productivity     │ local    │ local    │ enabled         │
│ tui-widgets      │ productivity     │ local    │ local    │ enabled         │
│ arxiv            │ research         │ builtin  │ builtin  │ enabled         │
│ blogwatcher      │ research         │ local    │ local    │ enabled         │
│ competitor-news… │ research         │ builtin  │ builtin  │ enabled         │
│ grounded-citati… │ research         │ builtin  │ builtin  │ enabled         │
│ llm-wiki         │ research         │ official │ official │ enabled         │
│ polymarket       │ research         │ official │ official │ enabled         │
│ rss-feeds        │ research         │ official │ official │ enabled         │
│ openhue          │ smart-home       │ local    │ local    │ enabled         │
│ reddit-reading   │ social-media     │ official │ official │ enabled         │
│ dogfood          │ software-develo… │ builtin  │ builtin  │ enabled         │
│ github           │ software-develo… │ builtin  │ builtin  │ enabled         │
│ hermes-agent-sk… │ software-develo… │ builtin  │ builtin  │ enabled         │
│ inspecting-herm… │ software-develo… │ official │ official │ enabled         │
│ n8n-workflow-pi… │ software-develo… │ local    │ local    │ enabled         │
│ node-inspect-de… │ software-develo… │ official │ official │ enabled         │
│ plan             │ software-develo… │ local    │ local    │ enabled         │
│                  │                  │          │          │ slash command   │
│                  │                  │          │          │ /plan           │
│                  │                  │          │          │ unavailable —   │
│                  │                  │          │          │ name taken by   │
│                  │                  │          │          │ built-in; use   │
│                  │                  │          │          │ /skill plan     │
│ requesting-code… │ software-develo… │ builtin  │ builtin  │ enabled         │
│ simplify-code    │ software-develo… │ builtin  │ builtin  │ enabled         │
│ spike            │ software-develo… │ builtin  │ builtin  │ enabled         │
│ systematic-debu… │ software-develo… │ builtin  │ builtin  │ enabled         │
│ test-driven-dev… │ software-develo… │ builtin  │ builtin  │ enabled         │
│ blocked-page-re… │ web              │ builtin  │ builtin  │ enabled         │
│ archive-extract… │ windows          │ local    │ local    │ enabled         │
└──────────────────┴──────────────────┴──────────┴──────────┴─────────────────┘
9 hub-installed, 32 builtin, 94 local — 135 enabled, 0 disabled
```

### C. AppData 根目录的条目

`C:\Users\fei\AppData\Local\hermes` 下除 `skills` 外，所有条目的 `LinkType` 都为空。目录：`.curator_backups`、`assets`、`attachments`、`audio_cache`、`backup`、`backups`、`bin`、`bootstrap-cache`、`bot_relay`、`cache`、`cron`、`desktop`、`desktop-plugins`、`gateway`、`gateway-service`、`hindsight`、`hooks`、`image_cache`、`images`、`installs`、`kanban`、`locks`、`logs`、`lsp`、`memories`、`pairing`、`pending`、`pending_messages`、`pets`、`platforms`、`plugin-update-checks`、`plugins`、`profiles`、`project-registry`、`runtime`、`sandboxes`、`scripts`、`serve_restart_pending`、`sessions`、`source-checks`、`state`、`state-snapshots`、`telemetry`、`terminal-sessions`、`tools`、`translation-system`、`vault`、`weixin`。根目录下的文件包括 `config.yaml`、`state.db`、`SOUL.md`、`profile.yaml`、`gateway_state.json` 等；`bin` 目录下有 `hermes.exe`、`hermes-acp.exe`。

### D. `hermes profiles --json` 完整输出

```json
{
  "result": "success",
  "data": {
    "profiles": [
      {
        "display_name": null,
        "enabled_count": 144,
        "kind": "default",
        "name": "default",
        "path": "C:\\Users\\fei\\AppData\\Local\\hermes",
        "skills_dir": "C:\\Users\\fei\\AppData\\Local\\hermes\\skills"
      },
      {
        "display_name": "AI绘画助手",
        "enabled_count": 30,
        "kind": "named",
        "name": "ai-u7ed8-u753b-u52a9-u624b",
        "path": "C:\\Users\\fei\\AppData\\Local\\hermes\\profiles\\ai-u7ed8-u753b-u52a9-u624b",
        "skills_dir": "C:\\Users\\fei\\AppData\\Local\\hermes\\profiles\\ai-u7ed8-u753b-u52a9-u624b\\skills"
      },
      {
        "display_name": "游戏助手",
        "enabled_count": 11,
        "kind": "named",
        "name": "game-assistant-win",
        "path": "C:\\Users\\fei\\AppData\\Local\\hermes\\profiles\\game-assistant-win",
        "skills_dir": "C:\\Users\\fei\\AppData\\Local\\hermes\\profiles\\game-assistant-win\\skills"
      }
    ],
    "root": "C:\\Users\\fei\\AppData\\Local\\hermes"
  },
  "errors": []
}
```

### E. `deploy status --json` 的部署记录

`agent:hermes`，60 条，`target_path` 的上级目录都是 `C:\Users\fei\.hermes\skills`：

```text
ok（55）：aws-lightsail-vps, clash-verge-local-rules, clash-verge-rev-config, cloud-vps-management, comfy,
comfy-agent-permissions, comfy-build, comfy-build-authoring, comfy-build-failures, comfy-build-pins,
comfy-cli, comfy-custom-nodes, comfy-custom-nodes-api-schema, comfy-custom-nodes-dependencies,
comfy-custom-nodes-frontend, comfy-custom-nodes-invocation, comfy-custom-nodes-migration,
comfy-custom-nodes-packaging, comfy-custom-nodes-search, comfy-custom-nodes-troubleshooting,
comfy-custom-nodes-validation, comfy-debug, comfy-deploy, comfy-deploy-failures, comfy-director,
comfy-relay, comfyui-management, credential-backends, credential-intake, credential-onboarding,
docker-management, docker-storage-management, frp-tunnel-management, gitea-management,
headscale-stun-diagnosis, headscale-tailnet-operations, headscale-troubleshooting, huorong-antivirus,
jellyfin-management, linux-headless-install, nas-docker-deployment, outline-manager,
reality-proxy-deployment, skill-manager-maintenance, telegram-forwarder-management,
vaultwarden-management, vps-bootstrap-hardening, weknora-manager, weknora-opensource-kb, weknora-search,
windows-context-menu-management, windows-desktop-troubleshooting, windows-directory-migration,
windows-file-forensics, windows-folder-display-name
paused_local_change（5）：hermes-memory, home-lab-operations, shared-credentials, windows-autostart, windows-local-ops
```

`hermes:default`，6 条，`target_path` 的上级目录都是 `C:\Users\fei\AppData\Local\hermes\skills`：

```text
ok（5）：cross-bot-handoff, ego-browser, game-file-editing, game-mod-research, steam-workshop-management
paused_local_change（1）：skill-manager-hermes
```

记录字段：`skill`、`status`、`target`、`target_path`、`synced_at`、`deployed_hash`、`source_hash`、`library_exists`、`deployment_blocks`（全部为空）。库内技能都在 `lobster` 域。

### F. `local-skills` 两个视角的条目示例

```text
agent local-skills hermes --json          → "managed": 60
  {"library_exists": true, "library_skill": "lobster/aws-lightsail-vps", "managed": true,
   "name": "aws-lightsail-vps", "path": "C:\\Users\\fei\\.hermes/skills\\aws-lightsail-vps",
   "status": "managed", "target": "agent:hermes", ...}
agent local-skills hermes:default --json  → "managed": 6
  {"library_exists": false, "managed": false,
   "name": "aws-lightsail-vps", "path": "C:\\Users\\fei\\AppData\\Local\\hermes\\skills\\aws-lightsail-vps",
   "status": "local", "target": "hermes:default", ...}
```

### G. 其他原始输出

`hermes --version` 之外，每次 `hermes` 命令启动时先打印一条提示，说明有一个 `serve` 进程等待手动重启：

```text
  ⚠ serve [default] pid 9012: manual restart still pending; this process may still serve pre-update code.
    Ask its owner to relaunch `hermes serve` / `hermes dashboard` (reconnect Desktop for an SSH backend).
```

`hermes skills list --help`（确认 `list` 是只读的列举命令）：

```text
usage: hermes skills list [-h] [--source {all,hub,builtin,local}] [--enabled-only]
```

两个 `hermes.exe` 启动器不是同一个文件：

```text
SHA256 511B62890F6072B2B3A998E5FF85309ADBEAFF97EB193FDA808365EF6224587A  C:\Users\fei\AppData\Local\hermes\bin\hermes.exe   （115003 字节，2026-11-05）
SHA256 2C1E5CF0D32C944E034B24EB482DFC74BE1C7012915BD8897588AD61AD9EFCA6  C:\SoftWare\AI\Hermes\bin\hermes.exe                （109231 字节，2026-11-04）
```

`C:\SoftWare\AI\Hermes\bin\hermes.exe` 内嵌脚本的关键行（与 AppData 启动器的差别只有 Python 版本和少一段更新恢复逻辑）：

```text
#!C:\Users\fei\AppData\Local\hermes\tools\python-3.14.7+20260901-win32-x64\python.exe -I
sys.path.insert(0, 'C:\\SoftWare\\AI\\Hermes')
os.environ['HERMES_HOME'] = os.environ.get('HERMES_HOME') or str(get_default_hermes_root())
```

`logs\bootstrap-installer.log`：

```text
2026-07-23T14:01:12.587188Z  INFO hermes_bootstrap_lib: Hermes installer starting mode=Install force_setup=false
2026-07-23T14:02:30.456437Z  INFO hermes_bootstrap_lib::bootstrap: bootstrap starting pin=Pin { commit: None, branch: Some("main") } kind=Ps1 include_desktop=true
2026-07-23T14:02:30.456556Z  INFO bootstrap.log: [bootstrap] downloading install.ps1 for main from GitHub
2026-07-23T14:05:16.247225Z ERROR hermes_bootstrap_lib::bootstrap: bootstrap FAILED stage=None error=resolve install script failed: reading body of https://raw.githubusercontent.com/NousResearch/hermes-agent/main/scripts/install.ps1: error decoding response body: error reading a body from connection: 远程主机强迫关闭了一个现有的连接。 (os error 10054)
```

`agent detect --json` 共列出 53 个 Agent；`hermes` 之外的条目与本题无关，未收录。
