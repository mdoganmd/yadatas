import { useCallback, useLayoutEffect, useReducer, useRef, useState } from "react";
import { recoveryWrite } from "../api/core";
import type { MdBackups } from "./mdBackups";
import { t } from "../i18n";
import type { NoticeOpts } from "../shell/NoticeBar";
import type { Tab } from "../tabs/tabs";

const EDIT_IDLE = 5_000;
const VIEW_IDLE = 2_000;
const MAX_WAIT = 300_000;
const RETRY_DELAY = 60_000;

interface DocumentSchedule {
  attemptedRev: number; // Yazılan ya da çekirdeğin atladığı sürüm, yeni değişiklik gelene kadar yeniden gönderilmez.
  pendingSince: number | null;
  retryAt: number | null;
  writing: boolean;
  warnedError: boolean;
  warnedMixed: boolean;
}

interface Options {
  tabs: readonly Tab[];
  enabled: boolean;
  blocked: boolean;
  setNotice(text: string, opts?: NoticeOpts): void;
  mdBackups?: MdBackups;
}

/** Zamanlama anahtarı: PDF için belge kimliği, Markdown için negatif sekme kimliği; kirli mi. */
const target = (tab: Tab): { key: number; dirty: boolean } | null =>
  tab.kind === "doc" && tab.doc ? { key: tab.doc.docId, dirty: tab.documentDirty } : tab.kind === "md" && tab.md ? { key: -tab.id, dirty: tab.dirty } : null;

export function useRecovery({ tabs, enabled, blocked, setNotice, mdBackups }: Options) {
  const [schedules] = useState(() => new Map<number, DocumentSchedule>());
  const [writes] = useState(() => new Set<Promise<void>>());
  const lastViewAt = useRef(-Infinity);
  const enabledAt = useRef(-Infinity);
  const wasEnabled = useRef(enabled);
  const closing = useRef(false);
  const [version, reschedule] = useReducer((n: number) => n + 1, 0);
  const noteViewActivity = useCallback(() => { if (enabled) lastViewAt.current = Date.now(); }, [enabled]);

  const pauseForClose = useCallback(() => {
    if (closing.current) return null;
    closing.current = true;
    // Komutlar Rust'ta farklı sırada başlayabilir; önce gönderilmiş yazmaları bitir.
    return { pending: writes.size > 0 ? Promise.all(writes) : null };
  }, [writes]);
  const resume = useCallback(() => { closing.current = false; reschedule(); }, []);
  const isClosing = useCallback(() => closing.current, []);

  useLayoutEffect(() => {
    if (!enabled && !schedules.size) { wasEnabled.current = false; return; }
    if (enabled && !wasEnabled.current) enabledAt.current = Date.now();
    wasEnabled.current = enabled;
    const open = new Set<number>();
    for (const tab of tabs) {
      const tg = tab.kind === "md" && !mdBackups ? null : target(tab);
      if (!tg) continue;
      const id = tg.key;
      open.add(id);
      let entry = schedules.get(id);
      if (enabled && tg.dirty && tab.editRev > 0) {
        if (!entry) {
          entry = { attemptedRev: 0, pendingSince: null, retryAt: null, writing: false, warnedError: false, warnedMixed: false };
          schedules.set(id, entry);
        }
        if (tab.editRev > entry.attemptedRev) {
          entry.pendingSince ??= Math.max(tab.lastEditAt, enabledAt.current);
        }
      } else if (entry) {
        entry.attemptedRev = 0;
        entry.pendingSince = null;
        entry.retryAt = null;
        if (tab.kind === "md" && !tg.dirty) void mdBackups?.discard(tab.id, tab.md?.backupId ?? null).catch(() => {}); // yazılanlar geri alınıp temize dönüldü: eski kopya kalmaz
      }
    }
    for (const id of schedules.keys()) if (!open.has(id)) schedules.delete(id);
    if (!enabled || blocked || closing.current) return;

    let timer: ReturnType<typeof setTimeout> | undefined;
    const schedule = (canWrite: boolean) => {
      if (closing.current) return;
      const now = Date.now();
      let next = Infinity;
      for (const tab of tabs) {
        const tg = tab.kind === "md" && !mdBackups ? null : target(tab);
        if (!tg?.dirty) continue;
        const id = tg.key, entry = schedules.get(id);
        if (!entry || entry.writing) continue;
        let due = entry.retryAt;
        if (entry.pendingSince !== null) {
          const quietEdit = Math.max(tab.lastEditAt, enabledAt.current) + EDIT_IDLE;
          due = Math.min(quietEdit, entry.pendingSince + MAX_WAIT, due ?? Infinity);
        }
        if (due === null) continue;
        due = Math.max(due, lastViewAt.current + VIEW_IDLE);
        if (!canWrite || due > now) { next = Math.min(next, due); continue; }

        const rev = tab.editRev;
        entry.attemptedRev = rev;
        entry.pendingSince = null;
        entry.retryAt = null;
        entry.writing = true;
        const current = () => schedules.get(id) === entry && entry.attemptedRev === rev && !closing.current;
        const m = tab.md;
        const run: Promise<string> = m && mdBackups && tab.kind === "md"
          ? mdBackups.write(tab.id, m.backupId, { original: tab.path, fileName: tab.fileName, text: m.text, lineEnding: m.lineEnding, bom: m.bom, editedAt: tab.lastEditAt, stamp: m.stamp }).then(() => "written")
          : recoveryWrite(tab.doc!.docId, rev, tab.lastEditAt, tab.pos.page);
        const write = run.then((outcome) => {
          if (outcome === "mixed" && current() && !entry.warnedMixed) {
            entry.warnedMixed = true;
            setNotice(t("recovery.mixed"));
          }
        }, () => {
          if (!current()) return;
          entry.retryAt = Date.now() + RETRY_DELAY;
          if (!entry.warnedError) {
            entry.warnedError = true;
            setNotice(t("recovery.writeFailed"), { kind: "error" });
          }
        }).finally(() => {
          writes.delete(write);
          entry.writing = false;
          reschedule();
        });
        writes.add(write);
      }
      if (next !== Infinity) timer = setTimeout(() => schedule(true), Math.max(0, next - now));
    };
    schedule(false);
    return () => clearTimeout(timer);
  }, [tabs, enabled, blocked, setNotice, version, schedules, writes, mdBackups]);

  return { noteViewActivity, pauseForClose, resume, isClosing };
}
