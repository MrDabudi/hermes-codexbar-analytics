import { useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { Amount, Box, Button, Choose, useText } from "./ui";
import {
  fmt,
  labels,
  parts,
  pct,
  price,
  usd,
  type Overview,
  type Row,
} from "./model";

function Breakdown({ row }: { row: Row }) {
  const t = useText(),
    l = labels(t),
    reduced = useReducedMotion();
  return (
    <motion.div
      key={row.date ?? "period"}
      data-date={row.date ?? "period"}
      aria-live="polite"
      initial={reduced ? false : { opacity: 0, y: 5 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.2 }}
    >
      <div className="line justify-between">
        <b>{row.date ?? t("Весь период", "Whole period")}</b>
        <Amount v={row} />
      </div>
      <div className="parts">
        <small>{t("Категория", "Category")}</small>
        <small>{l.total}</small>
        <small>{t("Оценка API", "API estimate")}</small>
      </div>
      {parts.map((k) => {
        const amount = row[k],
          cost = row[`api_${k}`],
          a = row.total ? amount / row.total : null,
          b =
            cost != null && Number(row.api) > 0
              ? Number(cost) / Number(row.api)
              : null;
        return (
          <div className="parts" key={k}>
            <span>{l[k]}</span>
            <div>
              {fmt(amount, t)}
              <div className="meter">
                <i style={{ width: 100 * (a ?? 0) + "%" }} />
              </div>
              <small>{pct(a, t)}</small>
            </div>
            <div>
              {price(
                {
                  total: amount,
                  api: cost,
                  priced:
                    row[`priced_${k}`] ??
                    (row.total != null && row.priced < row.total ? 0 : amount),
                },
                t,
              ).replace(" · API", "")}
              <div className="meter">
                <i
                  style={{
                    width: 100 * (b ?? 0) + "%",
                    background: "var(--cash)",
                  }}
                />
              </div>
              <small>{pct(b, t)}</small>
            </div>
          </div>
        );
      })}
      <small>
        {t(
          "Доля стоимости рассчитана по известным ценам.",
          "Cost share uses known prices.",
        )}
      </small>
    </motion.div>
  );
}
export function Usage({ d }: { d: Overview }) {
  const t = useText(),
    [selected, pick] = useState(""),
    [month, switchTo] = useState(""),
    reduced = useReducedMotion();
  const days = d.daily,
    n = days.length,
    duration = d.days || 1,
    s = d.summary,
    peak = days.reduce(
      (a, b) => ((b.total ?? 0) > (a.total ?? 0) ? b : a),
      days[0],
    ),
    max = peak?.total || 1;
  const months = [...new Set(days.map((x) => x.date!.slice(0, 7)))],
    current = month || months.at(-1)!,
    week = n <= 7;
  const shown = n > 42 ? days.filter((x) => x.date!.startsWith(current)) : days;
  const row = days.find((x) => x.date === selected) ?? s;
  if (!n) return <p>{t("Нет дней в периоде", "No days in range")}</p>;
  return (
    <>
      <div className="stats">
        {[
          [t("За период", "Period"), s],
          [
            t("В среднем за сутки", "Daily average"),
            {
              total: (s.total ?? 0) / duration,
              api: s.api == null ? null : String(Number(s.api) / duration),
              priced: s.priced / duration,
            },
          ],
          [`${t("Пик", "Peak")} · ${peak.date}`, peak],
        ].map(([label, v]) => (
          <Box key={String(label)} title={String(label)}>
            <Amount v={v as Row} />
          </Box>
        ))}
      </div>
      <div className="dash equal">
        <Box
          title={
            week ? t("По дням", "Daily usage") : t("Календарь", "Calendar")
          }
          action={
            n > 42 ? (
              <Choose
                label={t("Месяц", "Month")}
                value={current}
                change={(v) => {
                  switchTo(v);
                  pick("");
                }}
                options={Object.fromEntries(months.map((m) => [m, m]))}
              />
            ) : null
          }
        >
          <div
            className={week ? "week" : "calendar"}
            style={{
              gridTemplateColumns: `repeat(${week ? n : 7},minmax(0,1fr))`,
            }}
          >
            {!week &&
              t("Пн Вт Ср Чт Пт Сб Вс", "Mo Tu We Th Fr Sa Su")
                .split(" ")
                .map((name) => <small key={name}>{name}</small>)}
            {shown.map((day, i) => {
              const a = (day.total ?? 0) / max,
                active = day.date === selected,
                label = `${day.date} · ${fmt(day.total, t)} · ${price(day, t)}`;
              return (
                <button
                  key={day.date}
                  type="button"
                  title={label}
                  aria-label={label}
                  data-day={day.date}
                  aria-pressed={active}
                  onClick={() => pick(day.date!)}
                  style={{
                    gridColumn:
                      i === 0 && !week
                        ? ((new Date(day.date!).getUTCDay() + 6) % 7) + 1
                        : undefined,
                    background: week
                      ? undefined
                      : `color-mix(in srgb,var(--primary) ${a * 36}%,var(--muted))`,
                  }}
                >
                  {active && !reduced && (
                    <motion.span
                      className="selection"
                      layoutId="chosen-day"
                      transition={{
                        type: "spring",
                        visualDuration: 0.25,
                        bounce: 0,
                      }}
                    />
                  )}
                  {week && (
                    <>
                      <small>
                        {new Date(day.date!).toLocaleDateString(t("ru", "en"), {
                          timeZone: "UTC",
                          weekday: "short",
                        })}
                      </small>
                      <span>
                        <i style={{ height: 100 * a + "%" }} />
                      </span>
                    </>
                  )}
                  {day.date!.slice(-2)}
                </button>
              );
            })}
          </div>
          <small>
            {shown[0]?.date} — {shown.at(-1)?.date} ·{" "}
            {t("Ярче — больше токенов", "Darker means more tokens")}
          </small>
        </Box>
        <Box
          title={t("Состав расхода", "Usage mix")}
          action={
            <Button variant="outline" size="sm" onClick={() => pick("")}>
              {t("Весь период", "Whole period")}
            </Button>
          }
        >
          <Breakdown row={row} />
        </Box>
      </div>
    </>
  );
}
export function Costs({ d }: { d: Overview }) {
  const t = useText(),
    s = d.summary;
  return (
    <>
      <div className="dash equal">
        <Box title={t("Эквивалент по API", "API equivalent")}>
          <Breakdown row={s} />
        </Box>
        <Box title={t("Оплата за период", "Period costs")}>
          <div className="stat">
            {t("Известные списания", "Known charges")}
            <b>{usd(s.actual, t)}</b>
          </div>
          <div className="stat">
            {t("Оценка Hermes", "Hermes estimate")}
            <b>{usd(s.estimate, t)}</b>
          </div>
          <div className="stat">
            {t("Покрытие тарифами", "Rate coverage")}
            <b>{pct(s.total ? s.priced / s.total : null, t)}</b>
          </div>
          <small>
            {t(
              "Эквивалент API не является списанием.",
              "API estimates are not charges.",
            )}
          </small>
          <p>{s.tariffs?.join(" · ")}</p>
          {!!d.quality.unknown_prices?.length && (
            <p>
              {t("Нет тарифа", "No rate")}:{" "}
              {d.quality.unknown_prices.join(", ")}
            </p>
          )}
        </Box>
      </div>
      <Box title={t("Подписки", "Subscriptions")}>
        <p>
          {t(
            "Полные циклы без фильтров. Только работа в Hermes. Прогноз линейный.",
            "Full cycles, unfiltered. Hermes usage only. Linear forecast.",
          )}
        </p>
        {!d.subscriptions.length && (
          <small>
            {t(
              "Добавьте подписку в настройках.",
              "Add a subscription in Settings.",
            )}
          </small>
        )}
        {d.subscriptions.map((b) => (
          <div key={b.name} className="bill">
            <div>
              <b>{b.name}</b>
              <small className="block">
                {b.start} → {b.next}
              </small>
            </div>
            <Amount
              v={{
                total: b.total,
                api: b.api,
                priced: b.coverage === 1 ? b.total : 0,
              }}
            />
            <span>
              {t("Плата", "Fee")}
              <b>
                {b.fee} {b.currency}
              </b>
            </span>
            <span>
              {t("Разница", "Difference")}
              <b>{usd(b.saving, t)}</b>
            </span>
            <span>
              {t("Прогноз API", "Forecast")}
              <b>{usd(b.forecast, t)}</b>
            </span>
          </div>
        ))}
      </Box>
    </>
  );
}
