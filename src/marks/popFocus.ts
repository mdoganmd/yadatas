import { useEffect, useRef, type RefObject } from "react";

// Açılan kutuya odak girer; kutu kapanınca odak kaybolmuşsa (gövdede kaldıysa) açan düğmeye döner.
export function usePopFocus(box: RefObject<HTMLElement | null>, first: string) {
  const prev = useRef(document.activeElement as HTMLElement | null); // ilk çizimde alınır (StrictMode'un ikinci çalışmasında odak çoktan kutudadır)
  useEffect(() => {
    (box.current?.querySelector<HTMLElement>(first) ?? box.current)?.focus();
    return () => { const a = document.activeElement; if ((!a || a === document.body) && prev.current?.isConnected) prev.current.focus(); };
  }, []);
}
