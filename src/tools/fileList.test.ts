import { expect, it } from "vitest";
import { histReducer } from "./fileList";

it("reset empties ids, past and future", () => {
  const h = { ids: [3, 4], past: [[1], [1, 2]], future: [[5]] };
  expect(histReducer(h, { t: "reset" })).toEqual({ ids: [], past: [], future: [] });
});
