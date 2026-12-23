import { useEffect, useRef } from "react";
import { type FileStamp, mdOpen, mdStatus } from "../api/core";
import { t } from "../i18n";
import type { TabsAction, TabsState } from "../tabs/tabs";

export const MD_CHECK_MS = 2000;
const sameStamp = (a: FileStamp | null, b: FileStamp | null) => a === b || (!!a && !!b && a.size === b.size && a.mtimeMs === b.mtimeMs);

interface Deps {
  get(): TabsState;
  dispatch(a: TabsAction): void;
  isSaving(tabId: number): boolean;
  setNotice(text: string | null): void;
  /** Çakışma sorusu (useSave.resolveMdConflict). */
  resolveConflict(tabId: number, disk: FileStamp | null): Promise<unknown>;
}

/**
 * Açık Markdown sekmelerinin dosyalarını denetler (PDF döngüsünden ayrı): her MD_CHECK_MS'de ve pencere odaklanınca,
 * yalnız pencere görünürken. Kaydı süren sekme atlanır; yanıt geldiğinde sekmenin damgası değiştiyse (arada kayıt
 * ya da yeniden yükleme oldu) yanıt yok sayılır, böylece kendi kaydımız dış değişiklik sayılmaz.
 */
export function useMdWatch(deps: Deps) {
  const d = useRef(deps);
  d.current = deps;
  useEffect(() => {
    let gone = false;
    const busy = new Set<number>();
    const asked = new Set<number>(); // çakışma sorusu bu sekme için açıldı
    const check = () => {
      if (document.visibilityState === "hidden") return;
      const { get, dispatch, isSaving, setNotice, resolveConflict } = d.current;
      for (const x of get().tabs) {
        const stamp = x.md?.stamp ?? null;
        if (x.kind !== "md" || !x.md || !x.path || !stamp || busy.has(x.id) || isSaving(x.id)) continue;
        const path = x.path;
        busy.add(x.id);
        void mdStatus(path, stamp).then(async (r) => {
          const cur = () => { const c = get().tabs.find((v) => v.id === x.id); return gone || !c?.md || c.path !== path || isSaving(x.id) || !sameStamp(c.md.stamp, stamp) ? null : c; };
          let c = cur();
          if (!c) return;
          if (r.status === "same") { if (c.md!.diskGone) dispatch({ type: "mdGone", tabId: x.id, on: false }); return; }
          if (r.status === "missing") {
            if (!c.md!.diskGone) { dispatch({ type: "mdGone", tabId: x.id, on: true }); setNotice(t("external.missing")); }
            return;
          }
          if (!c.dirty) { // temiz: sessizce yeni hal (kaydırma ve imleç mdReloaded'da korunur)
            const o = await mdOpen(path, false);
            c = cur();
            if (c && !c.dirty) dispatch({ type: "mdReloaded", tabId: x.id, open: o });
            return;
          }
          if (!c.md!.conflict) { asked.delete(x.id); dispatch({ type: "mdConflict", tabId: x.id, on: true }); }
          if (asked.has(x.id) || get().activeId !== x.id) return; // karar verilmeden (Esc) kart her denetimde yeniden çıkmaz; Kaydet yine sorar
          asked.add(x.id);
          if (await resolveConflict(x.id, r.stamp) !== null) asked.delete(x.id);
        }).catch(() => {}).finally(() => busy.delete(x.id));
      }
    };
    const timer = setInterval(check, MD_CHECK_MS);
    window.addEventListener("focus", check);
    return () => { gone = true; clearInterval(timer); window.removeEventListener("focus", check); };
  }, []);
}
