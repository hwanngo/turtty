import type { AuditEntry } from "../api";
import type { Dictionary } from "../i18n/en";

/** The hub notes a new role, and who changed or removed one, as "operator, by Alice". */
export function activityDetail({ action, detail }: AuditEntry, t: Dictionary): string {
  if (action !== "change_role" && action !== "leave") return detail;
  const [, role, by] = /^(operator|viewer)?(?:(?:, |^)by (.*))?$/s.exec(detail) ?? [];
  if (!role && !by) return detail;
  return [role && t.roles[role as keyof typeof t.roles], by && t.changedBy(by)].filter(Boolean).join(", ");
}
