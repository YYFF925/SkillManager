/**
 * Hermes 档案中心的隐藏助手偏好：只影响界面显示，不触碰档案、技能与启用名单。
 * 本机 GUI 偏好存 localStorage，不随库同步；与 ChatPanel 隐藏聊天模型同一模式。
 */

const KEY = "sm-hidden-hermes-profiles";

/** 读取隐藏档案名单；解析失败或格式不对时回退空名单。 */
export function loadHiddenProfiles(): string[] {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) {
      return [];
    }
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) {
      return [];
    }
    return parsed.filter((item): item is string => typeof item === "string");
  } catch {
    return [];
  }
}

export function saveHiddenProfiles(names: string[]): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(names));
  } catch {
    // 存储不可用时放弃持久化，界面状态仍然生效。
  }
}
