import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: string[] = [];
let gate: (() => void) | null = null;
const write = vi.fn(async (a: { id: string | null }) => { calls.push(`w:${a.id}`); if (gate) await new Promise<void>((r) => { gate = r; }); return a.id ?? `n${calls.length}`; });
const discard = vi.fn(async (id: string) => { calls.push(`d:${id}`); });
vi.mock("../api/core", () => ({ mdRecoveryWrite: (a: { id: string | null }) => write(a), mdRecoveryDiscard: (id: string) => discard(id) }));

import { MdBackups } from "./mdBackups";

const rec = { original: null, fileName: "Adsız.md", text: "x", lineEnding: "lf" as const, bom: false, editedAt: 1, stamp: null };
beforeEach(() => { calls.length = 0; gate = null; write.mockClear(); discard.mockClear(); });

describe("MdBackups", () => {
  it("discard_waits_for_pending_write_then_next_write_opens_new_record", async () => {
    const ids: (string | null)[] = [];
    const b = new MdBackups((_tab, id) => ids.push(id));
    gate = () => {};
    const w = b.write(1, null, rec);
    await Promise.resolve();
    const d = b.discard(1, null);
    expect(discard).not.toHaveBeenCalled(); // yazma bitmeden silme gönderilmez
    gate!(); gate = null;
    await w; await d;
    expect(calls).toEqual(["w:null", "d:n1"]); // silinen, yazmanın döndürdüğü kimliktir
    await b.write(1, "stale-tab-id", rec); // sekmedeki eski kimlik yok sayılır
    expect(calls.at(-1)).toBe("w:null");
    expect(ids).toEqual(["n1", null, "n3"]);
  });
  it("seeds_from_tab_backup_id_and_discard_without_write_uses_it", async () => {
    const b = new MdBackups(() => {});
    await b.discard(2, "r7");
    expect(calls).toEqual(["d:r7"]);
    await b.discard(2, "r7"); // ikinci silme: yapılacak bir şey yok
    expect(calls).toEqual(["d:r7"]);
  });
  it("close_race_queued_write_cannot_recreate_record", async () => {
    const b = new MdBackups(() => {});
    gate = () => {};
    const w1 = b.write(3, null, rec); // sürüyor
    await Promise.resolve();
    const w2 = b.write(3, null, rec); // sırada
    b.close(3, null);
    const d = b.discard(3, null);
    gate!(); gate = null;
    await w1; await w2; await d;
    expect(calls).toEqual(["w:null", "d:n1"]); // ikinci yazma yapılmadı
    await b.write(3, null, rec); // kapanmış sekmeye sonradan gelen yazma da yok sayılır
    expect(calls).toEqual(["w:null", "d:n1"]);
  });
});
