import { type ReactNode, useEffect, useId, useLayoutEffect, useRef } from "react";
import { Icon, type IconName } from "../icons/Icon";

export interface DialogAction { label: string; kind: "primary" | "secondary" | "danger"; initialFocus?: boolean; disabled?: boolean; onClick(): void }
interface Props { title: ReactNode; /** Simge verilince başlık, simge ve soluk alt satırla `.rk-head` düzeninde çizilir. */ icon?: IconName; subtitle?: ReactNode; body?: string; children?: ReactNode; actions: DialogAction[]; onCancel(): void; className?: string; snapCenter?: boolean; /** Odak düğmede değil kutuda başlar: başıboş Enter/Boşluk yanıt sayılmaz. */ focusSelf?: boolean; /** Başlıkla aynı satırda küçük simge (`.dlg-head`). */ titleIcon?: IconName; /** Düğmelerin altında, kart genişliğinde alt bant. */ footer?: ReactNode }

const KIND_CLASS = { primary: "primary", secondary: "sec", danger: "sec dng" } as const;
const FOCUSABLE = 'button:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])';

/** Ortada, arka planı soluklaştıran uyarı kutusu: Escape iptal eder, odak kutuda kalır ve varsayılan olarak `primary` eylemde başlar. */
export function Dialog({ title, icon, subtitle, body, children, actions, onCancel, className, snapCenter, titleIcon, footer, focusSelf }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const cancel = useRef(onCancel);
  cancel.current = onCancel;
  const id = useId();
  useLayoutEffect(() => {
    const element = box.current, parent = element?.parentElement;
    if (!snapCenter || !element || !parent) return;
    const snap = () => {
      const outer = parent.getBoundingClientRect();
      const inner = element.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      const offset = (origin: number, available: number, size: number) =>
        `${Math.floor((origin + (available - size) / 2) * dpr) / dpr - origin}px`;
      element.style.left = offset(outer.left, outer.width, inner.width);
      element.style.top = offset(outer.top, outer.height, inner.height);
    };
    element.style.position = "absolute";
    snap();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(snap);
    observer.observe(element);
    observer.observe(parent);
    return () => observer.disconnect();
  }, [snapCenter]);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const initial = box.current?.querySelector<HTMLElement>("[data-initial-focus]");
    (focusSelf ? box.current : initial ?? box.current?.querySelector<HTMLElement>("[data-primary]:not(:disabled)") ?? box.current)?.focus();
    // Pencere düzeyinde ve yakalama aşamasında: altta açık başka bir pencerenin (ör. sayfa düzenleme) Escape'inden önce çalışır.
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); cancel.current(); } };
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("keydown", key, true); before?.focus?.(); };
  }, []);
  const trap = (e: React.KeyboardEvent) => {
    if (e.key !== "Tab") return;
    const focusable = [...e.currentTarget.querySelectorAll<HTMLElement>(FOCUSABLE)];
    const items = focusable.filter((el) => !(el instanceof HTMLInputElement && el.type === "radio" && !el.checked
      && focusable.some((other) => other instanceof HTMLInputElement && other.type === "radio" && other.name === el.name && other.checked)));
    if (items.length === 0) return;
    const first = items[0], last = items[items.length - 1], at = document.activeElement;
    const out = !e.currentTarget.contains(at) || at === e.currentTarget;
    if (e.shiftKey && (at === first || out)) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && (at === last || out)) { e.preventDefault(); first.focus(); }
  };
  return (
    <div className="dlg-scrim" role="presentation">
      <div ref={box} className={className ? `dlg glass ${className}` : "dlg glass"} role="alertdialog" aria-modal="true" aria-labelledby={id} aria-describedby={subtitle ? `${id}-s` : body ? `${id}-b` : undefined} tabIndex={-1} onKeyDown={trap}>
        {icon ? (
          <div className="rk-head">
            <span className="dico"><Icon name={icon} /></span>
            <div className="rk-ht"><h2 className="dlg-t" id={id}>{title}</h2>{subtitle && <span className="rk-info" id={`${id}-s`}>{subtitle}</span>}</div>
          </div>
        ) : titleIcon ? (
          <div className="dlg-head"><Icon name={titleIcon} /><h2 className="dlg-t" id={id}>{title}</h2></div>
        ) : <h2 className="dlg-t" id={id}>{title}</h2>}
        {children}
        {body && <p className="dlg-p" id={`${id}-b`}>{body}</p>}
        <div className="dlg-btns">
          {actions.map((a) => (
            <button key={a.label} type="button" className={`btn ${KIND_CLASS[a.kind]}`} disabled={a.disabled} data-primary={a.kind === "primary" ? "" : undefined}
              data-initial-focus={a.initialFocus ? "" : undefined} onClick={a.onClick}>{a.label}</button>
          ))}
        </div>
        {footer}
      </div>
    </div>
  );
}
