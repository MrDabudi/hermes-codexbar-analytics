import { collectPages } from "./exports";
import { useState } from "react";
import type { Access } from "./access";
import type { Page } from "./reports";
import { Button, Choose, useText } from "./ui";
import { labels, periods, type Query, type Overview } from "./model";
import { Input } from "./components/ui/input";
export function Export({
  api,
  route,
  rows,
}: {
  api: Access;
  route: string;
  rows?: object[];
}) {
  const t = useText(),
    [state, set] = useState("");
  async function download(csv: boolean) {
    set("busy");
    try {
      const list: object[] =
        rows ??
        (await collectPages((offset): Promise<Page> =>
          api.read(`${route}&limit=500&offset=${offset}`),
        ));
      const cols = Array.from(new Set(list.flatMap((x) => Object.keys(x))));
      const cell = (v: unknown) => {
        let text =
          typeof v === "object" && v != null
            ? JSON.stringify(v)
            : String(v ?? "");
        if (typeof v === "string" && /^\s*[=+@-]/.test(text)) text = "'" + text;
        return '"' + text.replaceAll('"', '""') + '"';
      };
      const text = csv
        ? "\ufeff" +
          [
            cols.map(cell).join(","),
            ...list.map((row) =>
              cols.map((k) => cell(Reflect.get(row, k))).join(","),
            ),
          ].join("\r\n")
        : JSON.stringify({ route, count: list.length, items: list }, null, 2);
      const link = document.createElement("a");
      link.download =
        "hermes-" + route.split("?")[0] + (csv ? ".csv" : ".json");
      link.href = URL.createObjectURL(
        new Blob([text], {
          type: csv ? "text/csv;charset=utf-8" : "application/json",
        }),
      );
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 1000);
      set("");
    } catch {
      set("error");
    }
  }
  return (
    <div className="line ml-auto">
      {state === "error" && (
        <span role="alert">
          {t(
            "Данные изменились или выгрузка прервалась. Повторите экспорт.",
            "Data changed or export failed. Retry export.",
          )}
        </span>
      )}
      {["CSV", "JSON"].map((k) => (
        <Button
          variant="outline"
          key={k}
          disabled={state === "busy"}
          onClick={() => download(k === "CSV")}
        >
          {k}
        </Button>
      ))}
    </div>
  );
}
export function Filters({
  query,
  update,
  d,
}: {
  query: Query;
  update: (q: Query) => void;
  d?: Overview;
}) {
  const t = useText(),
    l = labels(t),
    [open, toggle] = useState(false),
    [dates, chooseDates] = useState(false);
  function change(k: string, v: string) {
    const next = { ...query };
    if (v) next[k] = v;
    else delete next[k];
    update(next);
  }
  function period(p: string) {
    if (p === "custom") {
      chooseDates(true);
      return;
    }
    chooseDates(false);
    const next: Query = { ...query, period: p };
    delete next.from;
    delete next.to;
    update(next);
    localStorage.setItem("period", p);
  }
  return (
    <>
      <Choose
        label={t("Период", "Period")}
        value={dates ? "custom" : query.period}
        options={{ ...periods(t), custom: t("Свои даты", "Custom") }}
        change={period}
      />
      <Button
        variant="outline"
        aria-expanded={open}
        onClick={() => toggle(!open)}
      >
        {t("Фильтры", "Filters")}
      </Button>
      {(dates || query.period === "custom") && (
        <form
          className="line"
          onSubmit={(e) => {
            e.preventDefault();
            const fields = new FormData(e.currentTarget),
              from = String(fields.get("from")),
              to = String(fields.get("to"));
            if (from <= to) update({ ...query, period: "custom", from, to });
            else e.currentTarget.querySelector("input")?.focus();
          }}
        >
          <Input
            className="w-auto"
            aria-label={t("От", "From")}
            required
            type="date"
            name="from"
            defaultValue={query.from}
          />
          <Input
            className="w-auto"
            aria-label={t("До", "To")}
            required
            type="date"
            name="to"
            defaultValue={query.to}
          />
          <Button type="submit">{t("Применить", "Apply")}</Button>
        </form>
      )}
      {open && (
        <div className="fields w-full">
          {Object.entries({ provider: [], model: [], ...d?.choices }).map(
            ([k, list]) =>
              k === "provider" || k === "model" ? (
                <form
                  key={k + (query[k] ?? "")}
                  onSubmit={(e) => {
                    e.preventDefault();
                    change(
                      k,
                      String(new FormData(e.currentTarget).get(k) ?? ""),
                    );
                  }}
                >
                  <label htmlFor={"filter-" + k}>{l[k]}</label>
                  <div className="flex gap-1">
                    <Input
                      id={"filter-" + k}
                      name={k}
                      list={"choice-" + k}
                      defaultValue={query[k] ?? ""}
                      placeholder={t("Все", "All")}
                    />
                    <Button
                      type="submit"
                      variant="outline"
                      aria-label={t("Применить: ", "Apply: ") + l[k]}
                    >
                      ↵
                    </Button>
                  </div>
                  <datalist id={"choice-" + k}>
                    {list.map((v) => (
                      <option key={v} value={v} />
                    ))}
                  </datalist>
                </form>
              ) : (
                <label key={k}>
                  {l[k] ?? k}
                  <Choose
                    label={l[k] ?? k}
                    value={query[k] ?? ""}
                    options={{
                      "": t("Все", "All"),
                      ...Object.fromEntries(list.map((v) => [v, v])),
                    }}
                    change={(v) => change(k, v)}
                  />
                </label>
              ),
          )}
          <label>
            {t("Тарифы", "Rates")}
            <Choose
              label={t("Тарифы", "Rates")}
              value={query.prices ?? ""}
              options={{
                "": t("На дату", "Historical"),
                current: t("Текущие", "Current"),
              }}
              change={(v) => change("prices", v)}
            />
          </label>
          <Button
            variant="secondary"
            onClick={() =>
              update({
                period: query.period,
                ...(query.period === "custom"
                  ? { from: query.from, to: query.to }
                  : {}),
              })
            }
          >
            {t("Сбросить", "Reset")}
          </Button>
        </div>
      )}
    </>
  );
}
