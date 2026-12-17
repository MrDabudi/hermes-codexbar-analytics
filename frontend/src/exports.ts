type PageSlice<T> = {
  items: T[];
  count: number;
  offset: number;
  snapshot?: string;
};
// Перестановка между двумя страницами возможна даже при неизменном count.
export async function collectPages<T>(
  read: (offset: number) => Promise<PageSlice<T>>,
): Promise<T[]> {
  const rows: T[] = [];
  let count: number | undefined, revision: string | undefined;
  do {
    const page = await read(rows.length);
    if (count === undefined) {
      count = page.count;
      revision = page.snapshot;
    }
    if (
      page.count !== count ||
      page.offset !== rows.length ||
      !Number.isSafeInteger(count) ||
      count < 0 ||
      (!page.items.length && rows.length < count) ||
      rows.length + page.items.length > count
    )
      throw new Error("incomplete");
    if (page.snapshot !== revision || (!revision && page.items.length < count))
      throw new Error("snapshot");
    rows.push(...page.items);
  } while (rows.length < count);
  return rows;
}
