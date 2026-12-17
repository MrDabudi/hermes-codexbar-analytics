import { SettingsView } from "./settings";
import { lazy, Suspense } from "react";
const Report = lazy(() =>
  import("./reports").then((m) => ({ default: m.Report })),
);
import { Filters, Export } from "./tools";
import { Usage, Costs } from "./usage";
import { useState, useEffect } from "react";
import { Settings, RefreshCw } from "lucide-react";
import type { Access } from "./access";
import { Busy, Button, Problem, useText } from "./ui";
import {
  labels,
  groups,
  useRead,
  type Group,
  type Overview,
  type Query,
} from "./model";
import { Summary } from "./overview";
export function Dashboard({ api }: { api: Access }) {
  const t = useText(),
    l = labels(t);
  const [view, go] = useState("overview"),
    [group, groupBy] = useState<Group>("models"),
    [query, update] = useState<Query>({
      period: localStorage.getItem("period") || "7d",
    }),
    [tick, refresh] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => {
      if (!document.hidden) refresh((x) => x + 1);
    }, 60000);
    return () => clearInterval(timer);
  }, []);
  const q = new URLSearchParams(query).toString();
  const {
    data: d,
    failed,
    retry,
  } = useRead<Overview>(api, "overview?" + q, tick);
  function filter(
    key: string,
    v: string,
    scope?: { provider?: string; mode?: string; route?: string },
  ) {
    const next = { ...query };
    if (key === "model" && v && scope) {
      for (const k of ["provider", "route", "mode"] as const) {
        const value = scope[k];
        if (value) next[k] = value;
      }
    }
    if (v) next[key] = v;
    else delete next[key];
    update(next);
    go("overview");
  }
  function report(key: Group) {
    groupBy(key);
    go("reports");
  }
  const tabs: Query = {
    overview: t("Обзор", "Overview"),
    usage: t("Потребление", "Usage"),
    economics: t("Деньги", "Costs"),
    reports: t("Отчёты", "Reports"),
    settings: t("Настройки", "Settings"),
  };
  return (
    <>
      <nav>
        <div className="line wrap">
          {Object.entries(tabs).map(([key, title]) => (
            <Button
              key={key}
              size="sm"
              variant={view === key ? "secondary" : "ghost"}
              aria-current={view === key}
              aria-label={title}
              className={key === "settings" ? "ml-auto" : ""}
              onClick={() => go(key)}
            >
              {key === "settings" ? <Settings /> : title}
            </Button>
          ))}
        </div>
      </nav>
      <main>
        <div className="stack wrap">
          {view === "settings" ? (
            <SettingsView
              api={api}
              choices={d?.choices ?? {}}
              saved={(period) => {
                localStorage.setItem("period", period);
                update({ period });
                refresh((x) => x + 1);
              }}
            />
          ) : (
            <>
              <div className="line">
                <Filters query={query} update={update} d={d} />
                <Button
                  variant="outline"
                  size="icon"
                  aria-label={t("Обновить", "Refresh")}
                  onClick={() => refresh(tick + 1)}
                >
                  <RefreshCw />
                </Button>
                {Object.entries(query)
                  .filter(([k]) => !["period", "from", "to"].includes(k))
                  .map(([k, v]) => (
                    <Button
                      variant="secondary"
                      key={k}
                      onClick={() => filter(k, "")}
                      className="max-w-full"
                    >
                      <span className="truncate">
                        {l[k] ?? k}: {v}
                      </span>{" "}
                      ×
                    </Button>
                  ))}
                <small className="ml-auto">
                  {d?.updated &&
                    `${t("Обновлено", "Updated")} · ${new Date(d.updated).toLocaleString(t("ru", "en"), { timeZone: d.timezone })} · ${d.timezone}`}
                </small>
              </div>
              {failed ? (
                <Problem retry={retry} />
              ) : !d ? (
                <Busy />
              ) : d.summary.total == null ? (
                <p role="status">
                  {t("Источники недоступны", "Sources unavailable")}
                </p>
              ) : (
                <>
                  <small role="status">
                    {[
                      d.quality.sources === "stale" &&
                        t("Источники устарели", "Sources stale"),
                      d.quality.time === "estimated" &&
                        t("Даты приблизительные", "Estimated dates"),
                      d.quality.tokens === "partial" &&
                        t("Неполные счётчики", "Partial counters"),
                      d.quality.project === "partial" &&
                        t(
                          "Не все проекты определены",
                          "Partial project mapping",
                        ),
                      d.summary.assumed_tier &&
                        t("Базовая ставка", "Assumed base rate"),
                      d.summary.priced < d.summary.total &&
                        t(
                          "* В оценку вошли только известные тарифы",
                          "* Only known rates included",
                        ),
                      !d.summary.total &&
                        t("Нет расхода за период", "No usage in this period"),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </small>
                  {view === "usage" && <Usage key={q} d={d} />}
                  {view === "reports" && (
                    <div className="line">
                      {(Object.keys(groups) as Group[]).map((k) => (
                        <Button
                          key={k}
                          size="sm"
                          variant={k === group ? "default" : "outline"}
                          aria-pressed={k === group}
                          onClick={() => groupBy(k)}
                        >
                          {l[k]}
                        </Button>
                      ))}
                    </div>
                  )}
                  {["reports", "usage"].includes(view) && (
                    <Suspense fallback={<Busy />}>
                      <Report
                        api={api}
                        tick={tick}
                        key={view + group + q}
                        group={view === "usage" ? "daily" : group}
                        filter={filter}
                        q={q}
                      />
                    </Suspense>
                  )}
                  {view === "economics" && <Costs d={d} />}
                  {view === "overview" && (
                    <Summary data={d} filter={filter} report={report} />
                  )}
                  {["overview", "economics"].includes(view) && (
                    <Export
                      api={api}
                      route={view + "?" + q}
                      rows={view === "overview" ? [d.summary] : d.subscriptions}
                    />
                  )}
                </>
              )}
            </>
          )}
        </div>
      </main>
    </>
  );
}
