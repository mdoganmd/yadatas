import { mdRecoveryDiscard, mdRecoveryWrite } from "../api/core";

type Rec = Omit<Parameters<typeof mdRecoveryWrite>[0], "id">;
interface Slot { tail: Promise<unknown>; id: string | null; closed: boolean }

/**
 * Markdown sekmelerinin kurtarma kayıtları. Bir sekmenin yazma ve silme çağrıları sırayla gider
 * (bekleyen yazma bitmeden silme gönderilmez); silmeden sonra kimlik null olur ve sonraki yazma yeni kayıt açar.
 * Kimliğin tek doğru kaynağı burasıdır; sekmedeki `backupId` yalnız ilk tohumdur ve görünürlük için eşlenir.
 */
export class MdBackups {
  private slots = new Map<number, Slot>();
  constructor(private onId: (tabId: number, id: string | null) => void) {}

  private slot(tabId: number, seed: string | null): Slot {
    let s = this.slots.get(tabId);
    if (!s) { s = { tail: Promise.resolve(), id: seed, closed: false }; this.slots.set(tabId, s); }
    return s;
  }
  private chain<T>(s: Slot, op: () => Promise<T>): Promise<T> {
    const run = s.tail.then(op, op);
    s.tail = run.catch(() => {});
    return run;
  }

  write(tabId: number, seed: string | null, rec: Rec): Promise<string> {
    const s = this.slot(tabId, seed);
    return this.chain(s, async () => {
      if (s.closed) return s.id ?? ""; // sekme kapanıyor: sıradaki yazma kaydı yeniden oluşturamaz
      const id = await mdRecoveryWrite({ ...rec, id: s.id });
      s.id = id;
      this.onId(tabId, id);
      return id;
    });
  }

  discard(tabId: number, seed: string | null): Promise<void> {
    const s = this.slot(tabId, seed);
    return this.chain(s, async () => {
      if (s.id === null) return;
      await mdRecoveryDiscard(s.id); // hata: kimlik korunur, çağıran yutar
      s.id = null;
      this.onId(tabId, null);
    });
  }

  /** Sekme kapanıyor: bundan sonraki yazmalar yok sayılır (silme çalışır). Sekme kimlikleri yeniden kullanılmaz; kayıt silinmez. */
  close(tabId: number, seed: string | null) { this.slot(tabId, seed).closed = true; }
}
