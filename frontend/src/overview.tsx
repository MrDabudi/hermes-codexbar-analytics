import { useState } from "react";
import { Tabs } from "@animate-ui/react/primitives/base-ui/tabs";
import { ArrowUpRight } from "lucide-react";
import { Amount, Box, Button, useText } from "./ui";
import {
  fmt,
  identity,
  labels,
  pct,
  price,
  type Overview,
  type Row,
  type Group,
} from "./model";
function Graph({ days }: { days: Row[] }) {
  const t = useText(),
    [index, set] = useState<number | null>(null);
  if (!days.length) return null;
  const i = Math.min(index ?? days.length - 1, days.length - 1),
    d = days[i],
    max = Math.max(...days.map((x) => x.total ?? 0), 1);
  return (
    <div className="trend">
      <div className="line justify-between">
        <span>{d.date}</span>
        <Amount v={d} />
      </div>
      <div
        className="plot"
        style={{ "--points": days.length } as React.CSSProperties}
        onPointerMove={(e) => {
          const b = e.currentTarget.getBoundingClientRect();
          set(
            Math.max(
              0,
              Math.floor(((e.clientX - b.left) * days.length) / b.width),
            ),
          );
        }}
        onPointerLeave={() => set(null)}
      >
        {days.map((x, j) => (
          <i
            key={x.date}
            data-active={j === i}
            style={{ height: ((x.total ?? 0) / max) * 100 + "%" }}
          />
        ))}
        <input
          type="range"
          min={0}
          max={days.length - 1}
          value={i}
          aria-label={t("Расход по дням", "Daily usage")}
          aria-valuetext={`${d.date} · ${fmt(d.total, t)} ${t("токенов", "tokens")} · ${price(d, t)}`}
          onChange={(e) => set(+e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") set(null);
          }}
        />
      </div>
      <div className="line justify-between">
        <small>{days[0].date}</small>
        <small>{days.at(-1)?.date}</small>
      </div>
    </div>
  );
}
export function Summary({
  data: d,
  filter,
  report,
}: {
  data: Overview;
  filter: (key: string, v: string, scope?: Row) => void;
  report: (k: Group) => void;
}) {
  const t = useText(),
    l = labels(t),
    s = d.summary;
  const [mode, set] = useState<"models" | "providers">(
    localStorage.getItem("ranking") === "providers" ? "providers" : "models",
  );
  const delta =
    s.total != null && d.previous?.total != null
      ? s.total - d.previous.total
      : null;
  return (
    <div className="dash">
      <Box title={t("Токены за период", "Tokens this period")}>
        <div className="hero">
          <Amount v={s} />
          {!!delta && (
            <small>
              {delta > 0 ? "+" : ""}
              {fmt(delta, t)} {t("к прошлому периоду", "vs. prior period")}
            </small>
          )}
        </div>
        {(["today", "month"] as const).map((k) => (
          <div className="stat" key={k}>
            {k === "today"
              ? t("Сегодня", "Today")
              : t("Этот месяц", "This month")}
            <Amount
              v={{
                total: d[k],
                ...d[(k + "_cost") as "today_cost" | "month_cost"],
              }}
            />
          </div>
        ))}
        <small>
          {t(
            "Эквивалент по API — оценка, не списание.",
            "API equivalent is an estimate, not a charge.",
          )}
        </small>
      </Box>
      <Box title={t("Динамика токенов", "Token trend")}>
        <Graph days={d.daily} />
      </Box>
      <div className="full">
        <Box
          title={t("Вклад в расход", "Usage leaders")}
          action={
            <Button variant="ghost" onClick={() => report(mode)}>
              {mode === "models"
                ? t("Все модели", "All models")
                : t("Все провайдеры", "All providers")}
              <ArrowUpRight data-icon="inline-end" />
            </Button>
          }
        >
          <Tabs.Root
            value={mode}
            onValueChange={(v) => {
              if (v === "models" || v === "providers") {
                localStorage.setItem("ranking", v);
                set(v);
              }
            }}
          >
            <Tabs.List
              className="segment"
              aria-label={t("Разрез", "Breakdown")}
            >
              <Tabs.Tab value="models">{l.models}</Tabs.Tab>
              <Tabs.Tab value="providers">{l.providers}</Tabs.Tab>
              <Tabs.Indicator className="indicator" />
            </Tabs.List>
            {(["models", "providers"] as const).map((k) => (
              <Tabs.Panel key={k} value={k}>
                {d[k]
                  .filter((x) => x.total)
                  .slice(0, 5)
                  .map((x) => {
                    const share = s.total ? (x.total ?? 0) / s.total : 0;
                    return (
                      <div className="leader" key={identity(x)}>
                        <div>
                          <button
                            type="button"
                            className="link"
                            onClick={() => {
                              filter(
                                k === "providers" ? "provider" : "model",
                                x.name!,
                                k === "models" ? x : undefined,
                              );
                              if (k === "providers") {
                                set("models");
                                localStorage.setItem("ranking", "models");
                              }
                            }}
                          >
                            {x.name}
                          </button>
                          <small className="block">
                            {k === "models"
                              ? [x.provider, x.mode, x.route]
                                  .filter(Boolean)
                                  .join(" · ")
                              : `${l.models}: ${x.models?.length ?? "—"}`}
                          </small>
                        </div>
                        <div>
                          {pct(share, t)}
                          <div className="meter">
                            <i style={{ width: share * 100 + "%" }} />
                          </div>
                        </div>
                        <Amount v={x} />
                      </div>
                    );
                  })}
              </Tabs.Panel>
            ))}
          </Tabs.Root>
        </Box>
      </div>
    </div>
  );
}
