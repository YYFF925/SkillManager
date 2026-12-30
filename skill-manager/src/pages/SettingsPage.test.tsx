/**
 * 设置页（T110/T112）：按原型分区的区块顺序、块内只读展示行，以及既有行为的接线。
 *
 * 只验证界面与 core 输出之间的接线：区块顺序按 FR-056；只读行（部署方式/语言/关闭行为）
 * 不得渲染成可编辑控件；共享目录按系统用户主目录自动识别并只读展示。
 * Agent 检测区块来自 AgentSettings（FR-041），本页只断言它作为首个区块并带摘要与三个动作。
 */
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { SettingsPage } from "./SettingsPage";
import type { AgentView, SettingsView, VaultInfo } from "../services/client";

const vault: VaultInfo = { root: "/tmp/vault", remote: "https://example.invalid/vault.git", has_remote: true };

const settingsFixture: SettingsView = {
  theme: "system",
  font_scale: "default",
  auto_check_minutes: 60,
  git_auto_push: false,
};

/** 已检测且已启用的 Agent。 */
const codex: AgentView = {
  key: "codex",
  display_name: "Codex",
  domain: "code",
  detected: true,
  enabled: true,
  order: 0,
  skills_dir: "/tmp/codex/skills",
  skills_dir_default: "/tmp/codex/skills",
  skills_dir_custom: false,
  project_rel_dir: null,
  project_rel_dir_default: null,
  instructions_target: "/tmp/codex/AGENTS.md",
  icon: null,
  invert_in_dark: false,
};

/** 未检测到的内置 Agent：出现在「其他支持的 Agent」折叠区计数中。 */
const hermes: AgentView = {
  ...codex,
  key: "hermes",
  display_name: "Hermes Agent",
  domain: "lobster",
  detected: false,
  enabled: false,
  order: 1,
};

vi.mock("../lib/appUpdate", () => ({
  currentAppVersion: vi.fn(async () => "0.1.1"),
  checkForAppUpdate: vi.fn(async () => null),
}));

vi.mock("../services/client", () => ({
  checkNow: vi.fn(async () => ({
    trigger: "manual", interval_minutes: 60, timer_enabled: true, skipped_by_interval: false, not_due: false,
    upstream: { executed: true, status: "ok", detail: "上游检查完成" },
    pull: { executed: true, status: "ok", detail: "库同步完成" },
    tool_check: { executed: true, status: "error", detail: "工具检查失败：fixture" }, upstream_report: null,
  })),
  sharedDirGet: vi.fn(async () => "/tmp/home/.agents/skills"),
  listArchivedSkills: vi.fn(async () => []),
  setTheme: vi.fn(async () => settingsFixture),
  setFontScale: vi.fn(async () => settingsFixture),
  setAutoCheckMinutes: vi.fn(async () => settingsFixture),
  syncStatus: vi.fn(async () => ({
    vault: "/tmp/vault",
    remote: "https://example.invalid/vault.git",
    connected: true,
    branch: "main",
    uncommitted: [],
    dirty: false,
    conflict: false,
    conflicts: [],
    last_sync_at: null,
    auto_push: false,
  })),
  syncConflicts: vi.fn(async () => ({ has_conflict: false, conflicts: [], status: [], message: "" })),
  capacityReport: vi.fn(async () => ({
    vault: "/tmp/vault",
    total_size: 0,
    file_count: 0,
    skill_total_size: 0,
    skill_count: 0,
    skills: [],
    note: "统计排除 .git",
  })),
  diagnosticsReport: vi.fn(async () => ({
    generated_at: "2026-10-16T00:00:00Z",
    version: "0.1.0",
    os: "macos",
    arch: "arm64",
    vault: "/tmp/vault",
    state_dir: "/tmp/state",
    log_path: "/tmp/state/logs/app.log",
    crash_path: "/tmp/state/crash.log",
    last_check_at: null,
    last_sync_at: null,
    auto_check_minutes: 60,
    theme: "system",
    font_scale: "default",
    recent_logs: [],
    crashes: [],
    notes: [],
  })),
  diagnosticsExport: vi.fn(),
  // Agent 检测区块：默认名单与用例一致。
  agentDetect: vi.fn(async () => [codex, hermes]),
  agentEnable: vi.fn(),
  agentDisable: vi.fn(),
  agentReorder: vi.fn(),
  agentSetDir: vi.fn(),
  agentResetDir: vi.fn(),
  // 「立即检查」复用库页的上游检查与库同步两个既有函数。
  checkUpstream: vi.fn(async () => ({ repos: [], skills: [], candidates: [] })),
  onFetchProgress: vi.fn(async () => () => {}),
  syncPull: vi.fn(async () => ({
    outcome: "up_to_date",
    connected: true,
    remote: "https://example.invalid/vault.git",
    conflicts: [],
    deployments: [],
    deployment_errors: [],
    instructions_changed: false,
    instruction_targets: [],
    identity_changed: false,
    identity_targets: [],
    message: "与远端一致，无需拉取。",
  })),
  // Hermes 档案区块（FR-062）：档案发现只读本机事实。
  hermesProfiles: vi.fn(async () => ({
    root: "/tmp/home/.hermes",
    profiles: [
      {
        name: "default",
        display_name: null,
        kind: "default",
        path: "/tmp/home/.hermes",
        skills_dir: "/tmp/home/.hermes/skills",
        enabled_count: 1,
      },
      {
        name: "drawing",
        display_name: "绘画助手",
        kind: "named",
        path: "/tmp/home/.hermes/profiles/drawing",
        skills_dir: "/tmp/home/.hermes/profiles/drawing/skills",
        enabled_count: 0,
      },
    ],
  })),
}));

import { checkNow, sharedDirGet } from "../services/client";

afterEach(() => {
  vi.clearAllMocks();
  vi.unstubAllGlobals();
  localStorage.clear();
  vi.mocked(sharedDirGet).mockResolvedValue("/tmp/home/.agents/skills");
});

function renderSettings() {
  return render(
    <SettingsPage
      schedule={null}
      vault={vault}
      uploadFailure={null}
      onRetryUpload={async () => {}}
      settings={settingsFixture}
      onSettingsChange={() => {}}
      agents={[codex, hermes]}
      onAgentsChanged={() => {}}
      onOpenTarget={() => {}}
      onAppUpdateFound={() => {}}
      reloadToken={0}
    />,
  );
}

/** 页面上的顶层区块（每个 Panel 与 Agent 区块各是一个 section）。 */
function blocks(): HTMLElement[] {
  return Array.from(document.querySelectorAll("section"));
}

describe("SettingsPage · 区块顺序", () => {
  it("首个区块是「支持的 Agent」，含摘要与三个动作，后续区块按原型顺序排列", async () => {
    renderSettings();
    await waitFor(() =>
      expect(screen.getByRole("heading", { name: "支持的 Agent（1/2）" })).toBeTruthy(),
    );

    const sections = blocks();
    // 首个区块：标题（已检测数/内置总数）、摘要（已检测/已启用）与三个动作都在同一区块内。
    const first = sections[0];
    expect(first.textContent).toContain("支持的 Agent（1/2）");
    expect(first.textContent).toContain("已检测 1");
    expect(first.textContent).toContain("已启用 1");
    const scope = within(first);
    expect(scope.getByText("已检测到的 Agent 1")).toBeTruthy();
    expect(scope.getByRole("button", { name: "全部启用" })).toBeTruthy();
    expect(scope.getByRole("button", { name: "全部禁用" })).toBeTruthy();
    expect(scope.getByRole("button", { name: "重新检测" })).toBeTruthy();
    expect(scope.getByText("其他支持的 Agent（1）")).toBeTruthy();

    // 其余区块按 FR-056 顺序（代码块之外不再有 Agent 管理入口）。
    expect(sections[1].textContent).toContain("Hermes 档案");
    expect(sections[2].textContent).toContain("全局配置");
    expect(sections[3].textContent).toContain("自己的 SkillManagerVault 同步");
    expect(sections[4].textContent).toContain("后台检查与上游更新");
    expect(sections[5].textContent).toContain("诊断与日志");
    expect(sections.length).toBe(6);
  });
});

describe("SettingsPage · Hermes 档案隐藏", () => {
  it("列出全部档案（含 default），关闭开关写入隐藏名单，重新打开恢复", async () => {
    renderSettings();
    const heading = await screen.findByRole("heading", { name: "Hermes 档案" });
    const scope = within(heading.closest("section")!);
    expect(scope.getByText("default")).toBeTruthy();
    expect(scope.getByText("绘画助手")).toBeTruthy();

    // 关闭 default 的开关：档案进入隐藏名单并持久化。
    const defaultToggle = scope.getByRole("switch", { name: "在档案中心隐藏「default」" });
    expect(defaultToggle.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(defaultToggle);
    expect(defaultToggle.getAttribute("aria-checked")).toBe("false");
    expect(JSON.parse(localStorage.getItem("sm-hidden-hermes-profiles") ?? "[]")).toEqual(["default"]);

    // 重新打开：从隐藏名单移除。
    fireEvent.click(defaultToggle);
    expect(defaultToggle.getAttribute("aria-checked")).toBe("true");
    expect(JSON.parse(localStorage.getItem("sm-hidden-hermes-profiles") ?? "[]")).toEqual([]);
  });
});

describe("SettingsPage · 只读展示行", () => {
  it("部署方式/语言/关闭行为是纯展示，所在行没有任何可编辑控件", async () => {
    renderSettings();
    const global = await screen.findByRole("heading", { name: "全局配置" });
    const panel = global.closest("section")!;

    // 值以文本呈现。
    expect(within(panel).getByText("文件复制")).toBeTruthy();
    expect(within(panel).getByText("简体中文")).toBeTruthy();
    expect(within(panel).getByText("托盘模式")).toBeTruthy();

    // 每个只读行内：有标签与说明，且没有输入框、切换开关或分段按钮。
    for (const [label, value] of [
      ["部署方式", "文件复制"],
      ["语言", "简体中文"],
      ["关闭行为", "托盘模式"],
    ]) {
      const row = within(panel).getByText(value).closest("div")!.parentElement!;
      expect(within(row).getByText(label)).toBeTruthy();
      expect(within(row).queryByRole("textbox")).toBeNull();
      expect(within(row).queryByRole("switch")).toBeNull();
      expect(within(row).queryByRole("checkbox")).toBeNull();
      expect(within(row).queryByRole("button")).toBeNull();
    }
  });

  it("自动显示共享目录，且不提供手动修改入口", async () => {
    renderSettings();
    const global = await screen.findByRole("heading", { name: "全局配置" });
    const panel = global.closest("section")!;
    await waitFor(() => expect(within(panel).getByText("/tmp/home/.agents/skills")).toBeTruthy());
    expect(within(panel).queryByRole("textbox")).toBeNull();
    expect(within(panel).queryByRole("button", { name: /修改/ })).toBeNull();
  });
});

describe("SettingsPage · 远程壳", () => {
  it("远程模式隐藏托盘、关窗收起和检查更新", async () => {
    render(
      <SettingsPage
        schedule={null}
        vault={vault}
        uploadFailure={null}
        onRetryUpload={async () => {}}
        settings={settingsFixture}
        onSettingsChange={() => {}}
        agents={[codex, hermes]}
        onAgentsChanged={() => {}}
        onOpenTarget={() => {}}
        onAppUpdateFound={() => {}}
        reloadToken={0}
        remote
      />,
    );
    const global = await screen.findByRole("heading", { name: "全局配置" });
    const panel = global.closest("section")!;
    expect(within(panel).queryByText("托盘模式")).toBeNull();
    expect(within(panel).queryByText("托盘／菜单栏图标")).toBeNull();
    expect(within(panel).queryByRole("button", { name: "检查更新" })).toBeNull();
    expect(within(panel).getByRole("button", { name: "退出登录" })).toBeTruthy();
    await waitFor(() => expect(within(panel).getByText("0.1.1")).toBeTruthy());
  });

  it("桌面模式不显示登录保持时长与退出登录", async () => {
    renderSettings();
    const global = await screen.findByRole("heading", { name: "全局配置" });
    const panel = global.closest("section")!;
    expect(within(panel).queryByLabelText("登录保持时长（秒）")).toBeNull();
    expect(within(panel).queryByRole("button", { name: "退出登录" })).toBeNull();
  });

  it("远程模式点击退出登录调用 /auth/logout 并触发回调", async () => {
    const onLoggedOut = vi.fn();
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === "/auth/session-ttl") {
        return {
          ok: true,
          json: async () => ({ ok: true, seconds: 31104000 }),
        };
      }
      if (url === "/auth/logout" && init?.method === "POST") {
        return {
          ok: true,
          json: async () => ({ ok: true }),
        };
      }
      return { ok: false, json: async () => ({}) };
    });
    vi.stubGlobal("fetch", fetchMock);

    render(
      <SettingsPage
        schedule={null}
        vault={vault}
        uploadFailure={null}
        onRetryUpload={async () => {}}
        settings={settingsFixture}
        onSettingsChange={() => {}}
        agents={[codex, hermes]}
        onAgentsChanged={() => {}}
        onOpenTarget={() => {}}
        onAppUpdateFound={() => {}}
        reloadToken={0}
        remote
        onLoggedOut={onLoggedOut}
      />,
    );

    const ttlInput = (await screen.findByLabelText("登录保持时长（秒）")) as HTMLInputElement;
    await waitFor(() => expect(ttlInput.value).toBe("31104000"));

    fireEvent.click(screen.getByRole("button", { name: "退出登录" }));
    await waitFor(() => expect(onLoggedOut).toHaveBeenCalledTimes(1));
    expect(fetchMock).toHaveBeenCalledWith("/auth/logout", {
      method: "POST",
      credentials: "include",
    });
  });
});

describe("SettingsPage · 软件版本", () => {
  it("全局配置展示当前版本，并提供检查更新", async () => {
    renderSettings();
    const global = await screen.findByRole("heading", { name: "全局配置" });
    const panel = global.closest("section")!;
    await waitFor(() => expect(within(panel).getByText("0.1.1")).toBeTruthy());
    expect(within(panel).getByRole("button", { name: "检查更新" })).toBeTruthy();
    expect(within(panel).getByRole("button", { name: "查看归档" })).toBeTruthy();
    fireEvent.click(within(panel).getByRole("button", { name: "检查更新" }));
    expect(await screen.findByText("当前已是最新版本。")).toBeTruthy();
  });

  it("查看归档打开空归档管理", async () => {
    renderSettings();
    const global = await screen.findByRole("heading", { name: "全局配置" });
    const panel = global.closest("section")!;
    fireEvent.click(within(panel).getByRole("button", { name: "查看归档" }));
    expect(await screen.findByRole("heading", { name: "已归档技能" })).toBeTruthy();
    expect(screen.getByText("当前没有已归档技能。")).toBeTruthy();
  });
});

describe("SettingsPage · 立即检查", () => {
  it("统一检查展示上游、库同步与工具检查的独立结果", async () => {
    renderSettings();
    fireEvent.click(await screen.findByRole("button", { name: /立即检查/ }));
    await waitFor(() => expect(checkNow).toHaveBeenCalledTimes(1));
    expect(await screen.findByText("上游检查完成")).toBeTruthy();
    expect(screen.getByText("库同步完成")).toBeTruthy();
    expect(screen.getByText("工具检查失败：fixture")).toBeTruthy();
  });
});

describe("SettingsPage · 页面滚动", () => {
  it("页面本身作为滚动容器，避免被 AppShell 的 overflow-hidden 裁切", async () => {
    const { container } = renderSettings();
    await screen.findByRole("heading", { name: "支持的 Agent（1/2）" });
    const root = container.firstElementChild;
    expect(root?.className).toMatch(/min-h-0/);
    expect(root?.className).toMatch(/overflow-y-auto/);
  });
});
