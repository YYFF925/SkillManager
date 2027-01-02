import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { LibraryPage } from "./LibraryPage";
import {
  deployStatus,
  listSkills,
  renameCategory,
  skillShare,
  skillUnshare,
  type AgentView,
  type SkillSummary,
} from "../services/client";

vi.mock("../services/client", async (importOriginal) => ({
  ...await importOriginal<typeof import("../services/client")>(),
  listSkills: vi.fn(async () => ({ skills: [], total: 0, tag_candidates: [], categories: [] })),
  listPresets: vi.fn(async () => [{ domain: "code", id: "daily", name: "日常维护", order: 0, members: [] }]),
  deployStatus: vi.fn(async () => [{ skill: "code/alpha", target: "agent:codex" }]),
  renameCategory: vi.fn(async () => ({ domain: "code", from: "家庭运维", to: "脚本", affected: 1 })),
  skillShare: vi.fn(async (ref: string) => ({
    deployment_blocks: {},
    domain: "shared",
    name: ref.split("/")[1] ?? ref,
    category: null,
    comment: null,
    tags: [],
    description: ref,
    agents: null,
    oses: null,
    has_translation: false,
    translation_stale: false,
    vault_rel_dir: `shared/${ref.split("/")[1] ?? ref}`,
    path: `/tmp/shared/${ref.split("/")[1] ?? ref}`,
    entry_file: "SKILL.md",
    source: null,
    manager_error: null,
    presets: [],
  })),
  skillUnshare: vi.fn(async (ref: string, to: "code" | "lobster") => ({
    skill: {
      deployment_blocks: {},
      domain: to,
      name: ref.split("/")[1] ?? ref,
      category: null,
      comment: null,
      tags: [],
      description: ref,
      agents: null,
      oses: null,
      has_translation: false,
      translation_stale: false,
      vault_rel_dir: `${to}/${ref.split("/")[1] ?? ref}`,
      path: `/tmp/${to}/${ref.split("/")[1] ?? ref}`,
      entry_file: "SKILL.md",
      source: null,
      manager_error: null,
      presets: [],
    },
    cleanup: [],
  })),
}));

it("combines actual deployment, preset and text filters through the existing query", async () => {
  render(<LibraryPage domain="code" os="macos" agents={[]} reloadToken={0} onCount={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "指定部署目标" }));
  fireEvent.click(await screen.findByRole("option", { name: "agent:codex" }));
  fireEvent.click(screen.getByRole("button", { name: "所属预设" }));
  fireEvent.click(await screen.findByRole("option", { name: "日常维护" }));
  fireEvent.change(screen.getByPlaceholderText("搜索名称、中文注释、正文或标签…"), {
    target: { value: "alpha" },
  });
  await waitFor(() =>
    expect(listSkills).toHaveBeenLastCalledWith(
      expect.objectContaining({
        domain: "code",
        deployedTo: "agent:codex",
        preset: "daily",
        query: "alpha",
      }),
    ),
  );
  fireEvent.click(screen.getByRole("button", { name: "清除筛选" }));
  await waitFor(() => expect(listSkills).toHaveBeenLastCalledWith({ domain: "code" }));
});

it("puts skills unsupported on the current OS after supported ones", async () => {
  vi.mocked(listSkills).mockResolvedValue({
    skills: [
      {
        deployment_blocks: {},
        domain: "code",
        name: "linux-only",
        category: "家庭运维",
        comment: "不支持当前系统",
        tags: [],
        description: "仅 Linux",
        agents: null,
        oses: ["linux"],
        has_translation: false,
        translation_stale: false,
        vault_rel_dir: "code/家庭运维/linux-only",
        path: "/tmp/linux-only",
        entry_file: "SKILL.md",
        source: null,
        manager_error: null,
        presets: [],
      },
      {
        deployment_blocks: {},
        domain: "code",
        name: "macos-ready",
        category: "家庭运维",
        comment: "自建",
        tags: [],
        description: "当前系统可用",
        agents: null,
        oses: null,
        has_translation: false,
        translation_stale: false,
        vault_rel_dir: "code/家庭运维/macos-ready",
        path: "/tmp/macos-ready",
        entry_file: "SKILL.md",
        source: null,
        manager_error: null,
        presets: [],
      },
    ],
    total: 2,
    tag_candidates: [],
    categories: ["家庭运维"],
  });
  render(<LibraryPage domain="code" os="macos" agents={[]} reloadToken={0} onCount={vi.fn()} />);
  const linux = await screen.findByRole("button", { name: "linux-only" });
  const macos = screen.getByRole("button", { name: "macos-ready" });
  expect(macos.compareDocumentPosition(linux) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

function summary(name: string, category: string | null): SkillSummary {
  return {
    deployment_blocks: {},
    domain: "code",
    name,
    category,
    comment: null,
    tags: [],
    description: name,
    agents: null,
    oses: null,
    has_translation: false,
    translation_stale: false,
    vault_rel_dir: category ? `code/${category}/${name}` : `code/${name}`,
    path: `/tmp/${name}`,
    entry_file: "SKILL.md",
    source: null,
    manager_error: null,
    presets: [],
  };
}

it("packs unselected tag filter chips without extra button padding and ANDs multi-select", async () => {
  vi.mocked(listSkills).mockResolvedValue({
    skills: [],
    total: 0,
    tag_candidates: ["API", "Fork 维护"],
    categories: [],
  });
  render(<LibraryPage domain="code" os="macos" agents={[]} reloadToken={0} onCount={vi.fn()} />);
  const api = await screen.findByRole("button", { name: "API" });
  expect(api.className).toContain("px-0");
  expect(api.className).not.toContain("px-2");
  expect(api.querySelector("span")?.textContent).toBe("API");

  fireEvent.click(api);
  await waitFor(() =>
    expect(listSkills).toHaveBeenLastCalledWith(
      expect.objectContaining({
        domain: "code",
        tags: ["API"],
      }),
    ),
  );
  const selected = screen.getByRole("button", { name: "API" });
  expect(selected.className).toContain("px-2");
  expect(selected.className).toContain("bg-accent");
  expect(selected.querySelector("span")).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "Fork 维护" }));
  await waitFor(() =>
    expect(listSkills).toHaveBeenLastCalledWith(
      expect.objectContaining({
        domain: "code",
        tags: ["API", "Fork 维护"],
      }),
    ),
  );
});

it("renames categories inline without a dialog", async () => {
  vi.mocked(listSkills).mockResolvedValue({
    skills: [summary("alpha", "家庭运维"), summary("beta", null)],
    total: 2,
    tag_candidates: [],
    categories: ["家庭运维"],
  });
  render(<LibraryPage domain="code" os="macos" agents={[]} reloadToken={0} onCount={vi.fn()} />);
  expect(await screen.findByRole("button", { name: "重命名分类 家庭运维" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "重命名分类 未分类" })).toBeNull();
  expect(screen.queryByRole("button", { name: "重命名分类 全部分类" })).toBeNull();
  const all = screen.getByRole("button", { name: /全部分类/ });
  const uncategorized = screen.getByRole("button", { name: /未分类/ });
  const named = screen.getByText("家庭运维");
  expect(all.compareDocumentPosition(uncategorized) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(uncategorized.compareDocumentPosition(named) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.getByRole("button", { name: "新建分类" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "拖动排序 家庭运维" })).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "重命名分类 家庭运维" }));
  const input = await screen.findByLabelText("分类名称");
  fireEvent.change(input, { target: { value: "脚本" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(renameCategory).toHaveBeenCalledWith("code", "家庭运维", "脚本"));
});

it("keeps skill counts when a later skill_list fails", async () => {
  const onCount = vi.fn();
  vi.mocked(listSkills)
    .mockResolvedValueOnce({
      skills: [summary("alpha", "家庭运维")],
      total: 54,
      tag_candidates: [],
      categories: ["家庭运维"],
    })
    .mockRejectedValueOnce(new Error("skill_list超时（15s），请检查本机 Host 是否在线。"));
  const { rerender } = render(
    <LibraryPage domain="code" os="macos" agents={[]} reloadToken={0} onCount={onCount} />,
  );
  await waitFor(() => expect(onCount).toHaveBeenCalledWith(54));
  expect(screen.getByRole("button", { name: /全部分类/ }).textContent).toContain("54");
  rerender(<LibraryPage domain="code" os="macos" agents={[]} reloadToken={1} onCount={onCount} />);
  expect(await screen.findByText(/skill_list超时/)).toBeTruthy();
  expect(onCount).not.toHaveBeenCalledWith(0);
  expect(screen.getByRole("button", { name: /全部分类/ }).textContent).toContain("54");
});

it("does not treat a missing skill list as zero skills", async () => {
  const onCount = vi.fn();
  vi.mocked(listSkills).mockRejectedValue(new Error("设备离线，无法操作"));
  render(<LibraryPage domain="code" os="macos" agents={[]} reloadToken={0} onCount={onCount} />);
  expect(await screen.findByText(/设备离线/)).toBeTruthy();
  expect(onCount).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: /全部分类/ }).textContent).not.toContain("0");
});

it("pins the category rail and only scrolls it when categories overflow", async () => {
  vi.mocked(listSkills).mockResolvedValue({
    skills: [summary("alpha", "家庭运维"), summary("beta", null)],
    total: 2,
    tag_candidates: [],
    categories: ["家庭运维"],
  });
  const { container } = render(
    <LibraryPage domain="code" os="macos" agents={[]} reloadToken={0} onCount={vi.fn()} />,
  );
  await screen.findByText("家庭运维");
  expect(container.querySelector(".category-rail")).toBeTruthy();
  const label = screen.getByText("家庭运维");
  expect(label.className).toContain("truncate");
  const catButton = label.closest("button");
  expect(catButton).toBeTruthy();
  expect(label.nextElementSibling?.textContent).toBe("1");
  expect(label.nextElementSibling?.className).toContain("shrink-0");
});

it("renders skill name alone on row 1 and comment | description in a 2-line summary below", async () => {
  vi.mocked(listSkills).mockResolvedValue({
    skills: [
      { ...summary("very-long-skill-name", "家庭运维"), comment: "中文注释", description: "一段较长的技能简介" },
      { ...summary("comment-only", "家庭运维"), comment: "仅有注释", description: null },
      { ...summary("desc-only", "家庭运维"), comment: null, description: "仅有简介" },
    ],
    total: 3,
    tag_candidates: [],
    categories: ["家庭运维"],
  });
  render(<LibraryPage domain="code" os="macos" agents={[]} reloadToken={0} onCount={vi.fn()} />);
  const heading = (await screen.findByRole("button", { name: "very-long-skill-name" })).closest("h3");
  expect(heading?.textContent).toBe("very-long-skill-name");

  const both = screen.getByText("中文注释").closest("p");
  expect(both?.className).toContain("line-clamp-2");
  expect(both?.textContent).toBe("中文注释|一段较长的技能简介");
  expect(both?.getAttribute("title")).toBe("中文注释 | 一段较长的技能简介");

  const onlyComment = screen.getByText("仅有注释").closest("p");
  expect(onlyComment?.textContent).toBe("仅有注释");

  const onlyDesc = screen.getByText("仅有简介").closest("p");
  expect(onlyDesc?.textContent).toBe("仅有简介");
});

function agent(key: string, domain: "code" | "lobster", display_name: string): AgentView {
  return {
    key,
    domain,
    display_name,
    skills_dir: `/tmp/${key}`,
    skills_dir_custom: false,
    skills_dir_default: `/tmp/${key}`,
    project_rel_dir: null,
    project_rel_dir_default: null,
    instructions_target: `/tmp/${key}/AGENTS.md`,
    detected: true,
    enabled: true,
    order: 0,
    icon: null,
    invert_in_dark: false,
  };
}

it("renders blue 共享 badge, filters deployments by current library domain, and wires share/unshare + dual-domain warnings", async () => {
  const sharedCred: SkillSummary = {
    ...summary("cred", "通用"),
    domain: "shared",
    vault_rel_dir: "shared/通用/cred",
  };
  const codeAlpha = summary("alpha", "通用");
  const agents = [agent("codex", "code", "Codex"), agent("hermes", "lobster", "Hermes")];

  vi.mocked(listSkills).mockResolvedValue({
    skills: [sharedCred, codeAlpha],
    total: 2,
    tag_candidates: [],
    categories: ["通用"],
  });
  vi.mocked(deployStatus).mockResolvedValue([
    {
      skill: "shared/cred",
      target: "agent:hermes",
      target_path: "/tmp/hermes/cred",
      status: "ok",
      source_hash: null,
      deployed_hash: null,
      synced_at: null,
      library_exists: true,
      warning: undefined,
      deployment_blocks: {},
    },
    {
      skill: "code/alpha",
      target: "agent:codex",
      target_path: "/tmp/codex/alpha",
      status: "ok",
      source_hash: null,
      deployed_hash: null,
      synced_at: null,
      library_exists: true,
      warning: undefined,
      deployment_blocks: {},
    },
  ]);

  render(<LibraryPage domain="code" os="macos" agents={agents} reloadToken={0} onCount={vi.fn()} />);

  const sharedPill = await screen.findByText("共享");
  expect(sharedPill.className).toContain("pill-shared");
  expect(sharedPill.closest("h3")).toBeNull();
  expect(sharedPill.parentElement?.textContent).toContain("自建");

  // 指定部署目标只包含属于编码库的 codex，不混入龙虾域 hermes。
  fireEvent.click(screen.getByRole("button", { name: "指定部署目标" }));
  expect(await screen.findByRole("option", { name: "Codex" })).toBeTruthy();
  expect(screen.queryByRole("option", { name: "Hermes" })).toBeNull();

  // shared/cred 仅部署在 hermes（龙虾域），因此在编码库“本机未部署”中保留而“本机已部署”中不显示。
  fireEvent.click(screen.getByRole("button", { name: "本机未部署" }));
  expect(await screen.findByRole("button", { name: "cred" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "alpha" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "全部" }));

  // 非共享 alpha 菜单提供“升级为共享…”和“复制到另一库…”，确认后调用 skillShare。
  fireEvent.click(await screen.findByRole("button", { name: "更多操作 · alpha" }));
  expect(screen.getByRole("menuitem", { name: "复制到另一库…" })).toBeTruthy();
  fireEvent.click(screen.getByRole("menuitem", { name: "升级为共享…" }));
  fireEvent.click(await screen.findByRole("button", { name: "升级为共享" }));
  await waitFor(() => expect(skillShare).toHaveBeenCalledWith("code/alpha"));

  // 共享 cred 菜单隐藏“复制到另一库…”，提供“取消共享…”，确认后调用 skillUnshare。
  fireEvent.click(screen.getByRole("button", { name: "更多操作 · cred" }));
  expect(screen.queryByRole("menuitem", { name: "复制到另一库…" })).toBeNull();
  fireEvent.click(screen.getByRole("menuitem", { name: "取消共享…" }));
  fireEvent.click(await screen.findByRole("button", { name: "确认取消共享" }));
  await waitFor(() => expect(skillUnshare).toHaveBeenCalledWith("shared/cred", "code"));

  // 共享技能删除确认弹窗明确提示同时影响两库。
  fireEvent.click(screen.getByRole("button", { name: "更多操作 · cred" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "删除技能…" }));
  expect(await screen.findByText(/同时从编码库与龙虾库移除/)).toBeTruthy();
});
