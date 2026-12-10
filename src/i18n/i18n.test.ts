import { setLang, t } from "./index";
import { en } from "./en";
import { tr } from "./tr";

describe("i18n", () => {
  it("tr and en define exactly the same keys", () => { expect(Object.keys(tr).sort()).toEqual(Object.keys(en).sort()); });
  it("interpolates", () => { setLang("tr"); expect(t("rail.pageCounter", { current: 12, total: 180 })).toBe("Sayfa 12 / 180"); });
  it("no value is empty", () => { for (const v of [...Object.values(tr), ...Object.values(en)]) expect(v.trim()).not.toBe(""); });
});
