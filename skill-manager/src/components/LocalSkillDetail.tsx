/** 本机技能详情：Agent 页默认只读；Hermes 未升格技能可直接保存档案磁盘。 */
import { useCallback, useEffect, useState } from "react";

import { type LocalSkillReadView, type LocalSkillView } from "../services/client";
import { MarkdownView } from "./MarkdownView";
import { Badge, Button, Dialog, Notice, Segmented } from "./ui";

export function LocalSkillDetail({
  readFile,
  skill,
  onClose,
  onAdopt,
  onOpenInLibrary,
  onSave,
  adoptLabel = "纳入管理",
  unmanagedLabel = "仅本地",
}: {
  readFile: (file?: string) => Promise<LocalSkillReadView>;
  skill: LocalSkillView;
  onClose: () => void;
  onAdopt: () => void;
  onOpenInLibrary: (reference: string) => void;
  onSave?: (file: string, content: string) => Promise<void>;
  adoptLabel?: string;
  unmanagedLabel?: string;
}) {
  const [detail, setDetail] = useState<LocalSkillReadView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<"read" | "files">("read");
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);

  const load = useCallback(async (file?: string) => {
    try {
      const next = await readFile(file);
      setDetail(next);
      setDraft(next.text ?? "");
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  }, [readFile]);

  useEffect(() => { void load(); }, [load]);

  const editable = Boolean(onSave) && !skill.managed && detail?.text !== null && detail?.text !== undefined;

  async function save() {
    if (!onSave || !detail) {
      return;
    }
    setSaving(true);
    try {
      await onSave(detail.file, draft);
      await load(detail.file);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog
      title={skill.name}
      subtitle={skill.path}
      onClose={onClose}
      footer={
        <div className="ml-auto flex gap-2.5">
          <Button onClick={onClose}>关闭</Button>
          {editable && (
            <Button kind="primary" disabled={saving} onClick={() => void save()}>
              {saving ? "保存中…" : "保存"}
            </Button>
          )}
          {!skill.managed && <Button kind="primary" onClick={onAdopt}>{adoptLabel}</Button>}
          {skill.managed && skill.library_exists && skill.library_skill && (
            <Button kind="primary" onClick={() => onOpenInLibrary(skill.library_skill!)}>在技能库管理</Button>
          )}
        </div>
      }
    >
      {error && <Notice tone="danger">读取技能详情失败：{error}</Notice>}
      <div className="mb-4 flex items-center justify-between gap-3">
        <Segmented
          options={[{ value: "read", label: "正文" }, { value: "files", label: "文件" }]}
          value={tab}
          onChange={(value) => { setTab(value); if (value === "read") void load(); }}
        />
        <Badge tone={skill.managed ? "green" : "gray"}>
          {skill.managed ? "受管理 · 本机副本" : unmanagedLabel}
        </Badge>
      </div>
      {tab === "files" && detail && (
        <div className="mb-4 flex flex-wrap gap-2">
          {detail.files.map((file) => (
            <Button compact key={file} onClick={() => void load(file)}>{file}</Button>
          ))}
        </div>
      )}
      {detail && (
        <div>
          <p className="mb-2.5 font-mono text-[12px] text-muted">{detail.file}</p>
          {detail.text === null
            ? <Notice>该文件不是 UTF-8 文本（{detail.size} 字节），无法作为文本阅读。</Notice>
            : editable
              ? <textarea className="field-input min-h-[280px] w-full font-mono text-[13px] leading-[20px]" value={draft} onChange={(event) => setDraft(event.target.value)} />
              : detail.file.toLowerCase().endsWith(".md")
                ? <MarkdownView text={detail.text} />
                : <pre className="read-text">{detail.text}</pre>}
        </div>
      )}
    </Dialog>
  );
}
