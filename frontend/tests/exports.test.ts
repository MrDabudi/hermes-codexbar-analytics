import { test, expect } from "vitest";
import { collectPages } from "../src/exports";
test("501 rows cannot silently straddle two rankings with equal counts", async () => {
  const rows = Array.from({ length: 501 }, (_, n) => ({ name: `s-${n}` }));
  const read = async (offset: number) => ({
    count: 501,
    offset,
    items: rows.slice(offset, offset + 500),
    snapshot: "fixed",
  });
  expect(await collectPages(read)).toEqual(rows);
  await expect(
    collectPages(async (offset) =>
      offset
        ? { count: 501, offset, snapshot: "changed", items: [rows[499]] }
        : read(offset),
    ),
  ).rejects.toThrow("snapshot");
});
