import { useEffect, useState } from "react";
import { Input } from "./components/ui/input";
import { Field, FieldLabel } from "./components/ui/field";
import { Box, Busy, Button, Choose, Problem, useText } from "./ui";
import { labels, periods, useRead, type Overview, type Query } from "./model";
import { Access, HttpError } from "./access";
import { Export } from "./tools";

type Item = Record<string, unknown>;
type Config = {
  timezone: string;
  language: string;
  interval: number;
  period: string;
  catalog_days: number;
  subscriptions: Item[];
  prices: Item[];
  projects: Item[];
  roots: string[];
};
type Props = {
  api: Access;
  choices: Overview["choices"];
  saved: (period: string) => void;
};
export function SettingsView(props: Props) {
  const { api } = props,
    t = useText(),
    { data, failed, retry } = useRead<{ settings: Config }>(api, "settings");
  return (
    <>
      <Devices api={api} />
      {failed ? (
        <Problem retry={retry} />
      ) : data ? (
        <Editor {...props} initial={data.settings} />
      ) : (
        <Busy />
      )}
      <details>
        <summary>{t("Диагностика и журнал", "Diagnostics and audit")}</summary>
        <Diagnostics api={api} />
      </details>
    </>
  );
}
function Diagnostics({ api }: { api: Access }) {
  const t = useText(),
    { data, failed, retry } = useRead<{
      sources: Item[];
      audit: Item[];
      price_sources?: Item[];
      access_audit?: Item[];
    }>(api, "diagnostics");
  return failed ? (
    <Problem retry={retry} />
  ) : !data ? (
    <Busy />
  ) : (
    <Box
      title={t("Источники и события", "Sources and events")}
      action={
        <Button variant="outline" onClick={retry}>
          {t("Обновить", "Refresh")}
        </Button>
      }
    >
      <pre>
        {JSON.stringify(
          {
            sources: data.sources,
            price_sources: data.price_sources,
            audit: data.audit,
            access_audit: data.access_audit,
          },
          null,
          2,
        )}
      </pre>
      <Export api={api} route="pricing?sort=name" />
    </Box>
  );
}
function Devices({ api }: { api: Access }) {
  const t = useText(),
    [list, set] = useState<Awaited<ReturnType<Access["devices"]>>["items"]>(),
    [confirm, ask] = useState(""),
    [busy, wait] = useState(false),
    [error, fail] = useState(false);
  async function load(id?: string) {
    wait(true);
    fail(false);
    try {
      if (id) {
        const self = id === api.device;
        await api.revoke(id);
        if (self) return;
      }
      const { items } = await api.devices();
      if (id && items.some((x) => x.id === id)) throw new Error("device");
      set(items);
    } catch {
      fail(true);
    } finally {
      wait(false);
      ask("");
    }
  }
  useEffect(() => {
    void load();
  }, [api]);
  const time = (s: number) => new Date(s * 1000).toLocaleString(t("ru", "en"));
  return (
    <Box title={t("Доступ к аналитике", "Analytics access")}>
      {error ? (
        <Problem retry={() => load()} />
      ) : !list ? (
        <Busy />
      ) : (
        list.map((d) => (
          <div key={d.id} className="line py-1">
            <div className="mr-auto">
              <b>
                {d.id !== api.device ? d.id : api.desktop
                  ? t("Это приложение", "This app")
                  : t("Этот браузер", "This browser")}
              </b>
              <small className="block">
                {t("Привязан", "Enrolled")}: {time(d.created)} ·{" "}
                {t("Последний вход", "Last access")}: {time(d.last)}
              </small>
            </div>
            {confirm === d.id ? (
              <>
                <Button
                  variant="outline"
                  disabled={busy}
                  onClick={() => ask("")}
                >
                  {t("Отмена", "Cancel")}
                </Button>
                <Button
                  disabled={busy}
                  variant="destructive"
                  onClick={() => load(d.id)}
                >
                  {t("Подтвердить отзыв", "Confirm revocation")}
                </Button>
              </>
            ) : (
              <Button
                disabled={busy}
                variant="outline"
                onClick={() => ask(d.id)}
              >
                {t("Отозвать", "Revoke")}
              </Button>
            )}
          </div>
        ))
      )}
    </Box>
  );
}
const lists = ["subscriptions", "prices", "projects", "roots"] as const;
type List = (typeof lists)[number];
function Editor({ api, choices, saved, initial }: Props & { initial: Config }) {
  const t = useText(),
    [config, set] = useState(initial),
    [status, message] = useState(""),
    [busy, wait] = useState(false);
  const fields = {
    subscriptions: [
      "name",
      "provider",
      "mode",
      "fee",
      "extra",
      "currency",
      "start",
      "next",
      "model",
      "profile",
      "account",
      "route",
    ],
    prices: [
      "provider",
      "model",
      "start",
      "r0",
      "r1",
      "r2",
      "r3",
      "route",
      "source",
    ],
    projects: ["name", "path"],
    roots: ["path"],
  };
  const names: Query = {
    ...labels(t),
    fee: t("Цена", "Fee"),
    extra: t("Доплаты", "Extras"),
    currency: t("Валюта", "Currency"),
    next: t("Следующий платёж", "Next payment"),
    r0: t("Без кеша", "Uncached"),
    r1: t("Ответ", "Output"),
    r2: t("Чтение кеша", "Cache read"),
    r3: t("Запись кеша", "Cache write"),
    path: t("Путь", "Path"),
    subscriptions: t(
      "Подписки · плата за цикл",
      "Subscriptions · fee per cycle",
    ),
    prices: t("Тарифы API · USD за миллион", "API rates · USD per million"),
    roots: t("Дополнительные папки Hermes", "Additional Hermes roots"),
  };
  function rows(k: List): Item[] {
    return k === "roots" ? config.roots.map((path) => ({ path })) : config[k];
  }
  function update(k: List, items: Item[]) {
    set({ ...config, [k]: k === "roots" ? items.map((i) => i.path) : items });
    message("");
  }
  async function submit() {
    wait(true);
    message("");
    try {
      const next = { ...config, language: t("ru", "en") };
      if (!(await api.save(next)).saved) throw new Error("save");
      const { settings } = await api.read<{ settings: Config }>("settings");
      set(settings);
      saved(settings.period);
      message(t("Настройки сохранены.", "Settings saved."));
    } catch (e) {
      message(
        e instanceof HttpError && e.status === 400
          ? t(
              "Проверьте даты, денежные поля и пути.",
              "Check dates, amounts and paths.",
            )
          : t(
              "Сохранение не подтверждено. Откройте настройки заново для проверки.",
              "Save not confirmed. Reopen settings to verify.",
            ),
      );
    } finally {
      wait(false);
    }
  }
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
      onChange={() => message("")}
    >
      <Box
        title={t("Настройки", "Settings")}
        action={
          <Button type="submit" disabled={busy}>
            {t("Сохранить", "Save")}
          </Button>
        }
      >
        <fieldset disabled={busy} className="stack">
          <p role="status">{status}</p>
          <div className="fields">
            <label>
              {t("Часовой пояс", "Time zone")}
              <Input
                required
                value={config.timezone}
                onChange={(e) => set({ ...config, timezone: e.target.value })}
              />
            </label>
            <label>
              {t("Сбор, сек.", "Refresh, seconds")}
              <Input
                type="number"
                required
                min={30}
                max={3600}
                value={config.interval || ""}
                onChange={(e) => set({ ...config, interval: +e.target.value })}
              />
            </label>
            <label>
              {t("Каталог, дней · 0 = выкл.", "Catalog days · 0 = off")}
              <Input
                type="number"
                required
                min={0}
                max={365}
                value={config.catalog_days}
                onChange={(e) =>
                  set({ ...config, catalog_days: +e.target.value })
                }
              />
            </label>
            <label>
              {t("Период", "Period")}
              <Choose
                label={t("Период", "Period")}
                options={periods(t)}
                value={config.period}
                change={(period) => set({ ...config, period })}
              />
            </label>
          </div>
          <small>
            {t(
              "Укажите точные имена или выберите из подсказок. В ставках пустое поле означает неизвестную цену, 0 — бесплатно. Разделитель — точка.",
              "Use exact names or suggestions. Blank rates are unknown, 0 means free. Use decimal points.",
            )}
          </small>
          {Object.entries(choices).map(([k, opts]) => (
            <datalist key={k} id={"names-" + k}>
              {opts.map((v) => (
                <option key={v} value={v} />
              ))}
            </datalist>
          ))}
          {lists.map((k) => {
            const items = rows(k);
            return (
              <section className="stack" key={k}>
                <strong>
                  {names[k]} · {items.length}
                </strong>
                {items.map((item, i) => (
                  <div className="fields" key={i}>
                    {fields[k].map((key) => {
                      const rate = /^r\d$/.test(key),
                        rates = (item.rates ?? [null, null, null, null]) as (
                          string | null
                        )[],
                        index = Number(key[1]),
                        id = k + i + key;
                      return (
                        <Field key={key}>
                          <FieldLabel htmlFor={id}>{names[key]}</FieldLabel>
                          <Input
                            id={id}
                            list={choices[key] ? "names-" + key : undefined}
                            data-field={key}
                            type={
                              ["start", "next"].includes(key) ? "date" : "text"
                            }
                            required={
                              !rate &&
                              ![
                                "route",
                                "profile",
                                "account",
                                "source",
                              ].includes(key) &&
                              !(key === "model" && k === "subscriptions")
                            }
                            value={String(
                              (rate ? rates[index] : item[key]) ?? "",
                            )}
                            onChange={(e) => {
                              const v = e.target.value;
                              const field = rate
                                ? {
                                    rates: rates.map((a, j) =>
                                      index === j ? v.trim() || null : a,
                                    ),
                                  }
                                : { [key]: v };
                              update(
                                k,
                                items.map((x, j) =>
                                  i === j ? { ...item, ...field } : x,
                                ),
                              );
                            }}
                          />
                        </Field>
                      );
                    })}
                    <Button
                      type="button"
                      variant="outline"
                      onClick={() =>
                        update(
                          k,
                          items.filter((_, j) => i !== j),
                        )
                      }
                    >
                      {t("Убрать", "Remove")}
                    </Button>
                  </div>
                ))}
                <Button
                  type="button"
                  variant="outline"
                  className="self-start"
                  onClick={() =>
                    update(k, [
                      ...items,
                      k === "subscriptions"
                        ? { extra: "0", currency: "USD" }
                        : k === "roots"
                          ? { path: "" }
                          : {},
                    ])
                  }
                >
                  {k === "subscriptions"
                    ? t("Добавить подписку", "Add subscription")
                    : t("Добавить", "Add")}
                </Button>
              </section>
            );
          })}
        </fieldset>
      </Box>
    </form>
  );
}
