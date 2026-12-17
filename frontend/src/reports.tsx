import { useState, useMemo, useSyncExternalStore } from "react";
import { useTable, type ColumnDef } from "@tanstack/react-table";
import {
  DataGrid,
  dataGridFeatures,
  type DataGridFeatures,
} from "./components/reui/data-grid/data-grid";
import {
  DataGridTable,
  DataGridTableRowExpand,
} from "./components/reui/data-grid/data-grid-table";
import {
  Frame,
  FrameHeader,
  FramePanel,
  FrameFooter,
} from "./components/reui/frame";
import { ArrowDown, ArrowUp } from "lucide-react";
import type { Access } from "./access";
import { Amount, Busy, Button, Choose, Problem, useText } from "./ui";
import {
  fmt,
  identity,
  labels,
  pct,
  groups,
  useRead,
  type Row,
  type Group,
} from "./model";
import { Export } from "./tools";
export type Page = {
  snapshot?: string;
  items: Row[];
  offset: number;
  count: number;
  summary: Row;
  parallelism?: Record<string, number | null>;
};
type Props = {
  api: Access;
  q: string;
  tick: number;
  group: Group;
  filter: (key: string, v: string, scope?: Row) => void;
};
export function Report({ api, q, tick, group, filter }: Props) {
  const t = useText(),
    l = labels(t),
    daily = group === "daily";
  const [{ sort, desc, offset }, set] = useState({
    sort: daily ? "date" : "total",
    desc: true,
    offset: 0,
  });
  const route = `${group}?${q}&sort=${sort}&order=${desc ? "desc" : "asc"}`;
  const { data, failed, retry } = useRead<Page>(
    api,
    `${route}&limit=50&offset=${offset}`,
    tick,
  );
  const sorts = [
    daily ? "date" : "name",
    "total",
    "api",
    "calls",
    "sessions",
    "input",
    "read",
    "output",
    "last",
    ...(!daily ? ["days"] : []),
    ...(["sessions", "agents"].includes(group) ? ["start", "span"] : []),
  ];
  function order(key: string) {
    set({ sort: key, desc: key === sort ? !desc : true, offset: 0 });
  }
  return (
    <Frame spacing="sm">
      <FrameHeader>
        <div className="line">
          <Choose
            label={t("Сортировка", "Sort by")}
            value={sort}
            change={order}
            options={Object.fromEntries(sorts.map((k) => [k, l[k]]))}
          />
          <Button
            size="icon"
            variant="outline"
            aria-label={t("Менять порядок", "Reverse order")}
            onClick={() => order(sort)}
          >
            {desc ? <ArrowDown /> : <ArrowUp />}
          </Button>
          <Export api={api} route={route} />
        </div>
        {group === "tasks" && data && (
          <small>
            {t("Рассуждения", "Reasoning")}: {fmt(data.summary.reasoning, t)} ·{" "}
            {l.read}: {fmt(data.summary.read, t)} ·{" "}
            {t("Вспомогательные токены", "Auxiliary tokens")}:{" "}
            {fmt(data.summary.auxiliary, t)}
          </small>
        )}
        {data?.parallelism && (
          <small>
            {t("Параллельность · пик / средняя", "Concurrency · peak / mean")}:{" "}
            {fmt(data.parallelism.peak, t)} / {fmt(data.parallelism.average, t)}
          </small>
        )}
      </FrameHeader>
      <FramePanel className="p-0">
        {failed ? (
          <Problem retry={retry} />
        ) : data ? (
          <Grid {...{ data, group, filter, sort, desc, order }} />
        ) : (
          <Busy />
        )}
      </FramePanel>
      {data && (
        <FrameFooter>
          <div className="line">
            <small className="mr-auto">
              {data.count ? offset + 1 : 0}–{offset + data.items.length} /{" "}
              {data.count}
            </small>
            <Button
              variant="outline"
              disabled={!offset}
              onClick={() => set({ sort, desc, offset: offset - 50 })}
            >
              {t("Назад", "Back")}
            </Button>
            <Button
              variant="outline"
              disabled={offset + 50 >= data.count}
              onClick={() => set({ sort, desc, offset: offset + 50 })}
            >
              {t("Дальше", "Next")}
            </Button>
          </div>
        </FrameFooter>
      )}
    </Frame>
  );
}
function watchWidth(notify: () => void) {
  window.addEventListener("resize", notify);
  return () => window.removeEventListener("resize", notify);
}
function Grid({
  data,
  group,
  filter,
  sort,
  desc,
  order,
}: Pick<Props, "filter" | "group"> & {
  data: Page;
  sort: string;
  desc: boolean;
  order: (k: string) => void;
}) {
  const t = useText(),
    l = labels(t),
    daily = group === "daily";
  const mode = useSyncExternalStore(watchWidth, () =>
    innerWidth <= 520 ? "narrow" : innerWidth <= 780 ? "medium" : "wide",
  );
  const columns = useMemo<ColumnDef<DataGridFeatures, Row>[]>(() => {
    function title(key: string) {
      return (
        <button type="button" className="sort" onClick={() => order(key)}>
          {l[key]}
          {sort === key && (desc ? " ↓" : " ↑")}
        </button>
      );
    }
    const name = daily ? "date" : "name",
      aux = group === "agents" || group === "sessions" ? "span" : "sessions";
    const cols: ColumnDef<DataGridFeatures, Row>[] = [
      {
        id: name,
        accessorKey: name,
        header: () => title(name),
        cell: ({ row: { original: r } }) =>
          daily ? (
            r.date
          ) : (
            <>
              <button
                className="link"
                type="button"
                onClick={() =>
                  filter(
                    groups[group],
                    r.name!,
                    group === "models" ? r : undefined,
                  )
                }
              >
                {r.name}
              </button>
              <small className="block">
                {[r.provider, r.mode, r.route].filter(Boolean).join(" · ")}
              </small>
            </>
          ),
      },
      {
        id: "total",
        accessorKey: "total",
        header: () => title("total"),
        cell: ({ row }) => <Amount v={row.original} />,
      },
      {
        id: "share",
        header: t("Доля", "Share"),
        cell: ({ row }) =>
          pct(
            data.summary.total
              ? (row.original.total ?? 0) / data.summary.total
              : null,
            t,
          ),
        meta: { headerClassName: "share", cellClassName: "share" },
      },
      ...(["calls", aux] as const).map(
        (k): ColumnDef<DataGridFeatures, Row> => ({
          id: k,
          accessorKey: k,
          header: () => title(k),
          cell: ({ row }) => fmt(row.original[k], t),
          meta: { headerClassName: "optional", cellClassName: "optional" },
        }),
      ),
      {
        id: "expand",
        header: "",
        cell: ({ row }) => <DataGridTableRowExpand row={row} />,
        meta: {
          headerClassName: "expand",
          cellClassName: "expand",
          expandedContent: (r) => (
            <dl className="detail">
              {Object.entries(r).map(([k, v]) => (
                <div key={k}>
                  <dt>{k}</dt>
                  <dd>
                    {v == null
                      ? "—"
                      : typeof v === "object"
                        ? JSON.stringify(v)
                        : String(v)}
                  </dd>
                </div>
              ))}
            </dl>
          ),
        },
      },
    ];
    // Filter column definitions, not cells: the grid also generates a colgroup.
    return cols.filter(
      (col) =>
        mode === "wide" ||
        (col.meta?.cellClassName !== "optional" &&
          (mode !== "narrow" || col.id !== "share")),
    );
  }, [data, group, sort, desc, t, mode]);
  const table = useTable({
    features: dataGridFeatures,
    columns,
    data: data.items,
    getRowId: identity,
    getRowCanExpand: () => true,
    manualPagination: true,
    manualSorting: true,
    rowCount: data.count,
    initialState: {
      sorting: [{ id: sort, desc }],
      pagination: { pageIndex: data.offset / 50, pageSize: 50 },
    },
  });
  return (
    <DataGrid
      table={table}
      recordCount={data.count}
      emptyMessage={t("Нет строк", "No rows")}
      i18n={{
        labels: {
          expandRow: t("Раскрыть", "Expand"),
          collapseRow: t("Свернуть", "Collapse"),
        },
      }}
      tableLayout={{ dense: true, width: "auto" }}
      tableClassNames={{ base: "report" }}
    >
      <DataGridTable />
    </DataGrid>
  );
}
