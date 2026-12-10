import { useCallback, useRef, useState } from "react";
import { initialTabs, tabsReducer, type TabsAction, type TabsState } from "./tabs";

/** The ref is updated synchronously, so get() is current even between renders. */
export function useTabs(): { state: TabsState; dispatch(a: TabsAction): void; get(): TabsState } {
  const ref = useRef<TabsState>(initialTabs);
  const [state, setState] = useState<TabsState>(initialTabs);
  const dispatch = useCallback((a: TabsAction) => {
    ref.current = tabsReducer(ref.current, a);
    setState(ref.current);
  }, []);
  const get = useCallback(() => ref.current, []);
  return { state, dispatch, get };
}
