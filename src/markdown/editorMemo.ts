/** Sekme başına düzenleyici belleği (geri alma geçmişi, seçim, kaydırma): okuma moduna geçip dönünce korunur. CodeMirror'a bağlı değil: App bunu açılışta yüklemek zorunda kalmasın. */
export interface EditorMemo { json: { doc: string }; top: number }
const memo = new Map<number, EditorMemo>();
export const saveEditor = (tabId: number, m: EditorMemo) => { memo.set(tabId, m); };
export const takeEditor = (tabId: number) => memo.get(tabId);
export const forgetEditor = (tabId: number) => { memo.delete(tabId); };
/** Kapanan sekmelerin belleğini bırakır (App, sekme listesi değişince çağırır). */
export const pruneEditors = (alive: number[]) => { for (const id of [...memo.keys()]) if (!alive.includes(id)) memo.delete(id); };
