defineProvider({
  id: "hermes-analytics",
  name: "Hermes Analytics",
  topLevel: true,
  icon: {
    monogram: "HA",
    tint: "#208979",
    svg: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path fill="#000" d="M2 5h6v12l5-4V3h6v9l5 4V5h6v22h-6v-5l-8-6-8 6v5H2Z"/></svg>',
  },
  endpoints: [{ setting: "BASE_URL", policy: "https-or-private-network-http" }],
  dashboardURL: { setting: "BASE_URL" },
  auth: { type: "bearer", secret: "CARD_KEY" },
  settings: [
    {
      key: "BASE_URL",
      title: "Адрес службы",
      subtitle: "Локальный адрес с портом из настройки службы",
      type: "plain",
    },
    {
      key: "VIEW",
      title: "Вид карточки",
      type: "plain",
      subtitle: "brief — обзор · money — деньги · full — все данные",
    },
    { key: "CARD_KEY", title: "Ключ карточки", type: "secure" },
    {
      key: "PRICES",
      title: "Тарифы",
      type: "plain",
      subtitle: "reference — на дату · current — текущие",
    },
    {
      key: "PERIOD",
      title: "Период",
      subtitle:
        "7d · today, yesterday, 24h, 7d, 30d, 90d, month, previous, all",
      type: "plain",
    },
  ],
  async fetchUsage(ctx) {
    const base = (ctx.settings.get("BASE_URL") || "").trim().replace(/\/$/, "");
    if (!/^http:\/\/127\.0\.0\.1:[1-9]\d{0,4}$/.test(base))
      throw new Error("Укажите локальный адрес 127.0.0.1 с портом");
    const period = (ctx.settings.get("PERIOD") || "7d").trim();
    if (
      ![
        "today",
        "yesterday",
        "24h",
        "7d",
        "30d",
        "90d",
        "month",
        "previous",
        "all",
      ].includes(period)
    )
      throw new Error(
        "Период: today, yesterday, 24h, 7d, 30d, 90d, month, previous, all",
      );
    const prices = (ctx.settings.get("PRICES") || "reference").trim();
    if (!["reference", "current"].includes(prices))
      throw new Error("Режим цен: reference или current");
    let raw;
    try {
      raw = (
        await ctx.http.getJSON(
          base + "/api/v1/codexbar?period=" + period + "&prices=" + prices,
          { timeoutSeconds: 4 },
        )
      ).json;
    } catch (_) {
      throw ctx.fail.providerUnavailable(
        "Проверьте службу Hermes Analytics и ключ карточки",
      );
    }
    if (
      !raw ||
      typeof raw !== "object" ||
      !("schema" in raw) ||
      raw.schema !== 1
    )
      throw ctx.fail.parseFailure("Неверный ответ Hermes Analytics");
    if ("unavailable" in raw)
      throw ctx.fail.providerUnavailable("Нет доступных источников Hermes");
    /** @typedef {{name:string, total:number, priced:number, api:string|null}} Entry */
    /** @typedef {{start:string,next:string,fee:string,currency:string,saving:string|null,factor:string|null}} Bill */
    const data =
      /** @type {{schema:1,summary:Record<string,number|string|null>,quality:{sources:string,unknown_prices:string[],time:string},profiles_found:number,updated:string,providers:Entry[],models:Entry[],daily:{date:string,total:number,api?:string|null,priced?:number}[],subscriptions:Bill[]}} */ (
        raw
      );
    const s = data.summary;
    if (
      !s ||
      !Number.isFinite(s.total) ||
      !Array.isArray(data.daily) ||
      !data.quality
    )
      throw ctx.fail.parseFailure("Нет счётчиков v1");
    /** @param {number|string|null} n */
    const num = (n) =>
      n == null
        ? "—"
        : Number(n) >= 1e9
          ? (Number(n) / 1e9).toFixed(2) + " млрд"
          : Number(n) >= 1e6
            ? (Number(n) / 1e6).toFixed(2) + " млн"
            : Number(n) >= 1e3
              ? (Number(n) / 1e3).toFixed(1) + " тыс."
              : String(n);
    /** @param {number|string|null} n */
    const money = (n) =>
      n == null
        ? "—"
        : Number(n) > 0 && Number(n) < 0.01
          ? "<0,01 $"
          : Number(n).toFixed(2).replace(".", ",") + " $";
    /** @param {{total:number,api?:string|null,priced?:number}} item */
    const cost = (item) =>
      item.api == null
        ? item.total
          ? "нет тарифа"
          : "нет данных"
        : "≈ " +
          money(item.api) +
          (item.priced != null && item.priced < item.total ? "*" : "");
    /** @param {number|string|null} n @param {number|string|null} amount @param {number|string|null} known */
    const pair = (n, amount, known) =>
      num(n).replace(".", ",") +
      " · " +
      (amount == null
        ? "—"
        : "≈ " +
          money(amount) +
          (known != null && Number(known) < Number(n) ? "*" : ""));
    const points = data.daily
      .slice(-120)
      .map((d) => ({ label: d.date + " · API " + cost(d), value: d.total }));
    /** @param {string} label @param {unknown} value */
    const line = (label, value) => ({
      label: String(label).slice(0, 95),
      value: String(value).slice(0, 110),
    });
    /** @param {string} name */
    const short = (name) => {
      const [model, route] = name.split(" · ");
      if (!route) return model === "?" ? "Без маршрута" : model;
      const [provider, mode] = route.split(" / ");
      const via = provider === "?" ? "н/д" : provider;
      return model + " · " + via + (mode === "api" ? " / API" : "");
    };
    /** @param {Entry[]} items */
    const top = (items) =>
      items.length
        ? items.map((x) =>
            line(
              short(x.name),
              num(x.total).replace(".", ",") + " · " + cost(x),
            ),
          )
        : [line("Данные", "—")];
    const bill = data.subscriptions.flatMap((x) => [
      line(
        x.start + " → " + x.next,
        Number(x.fee).toFixed(2) + " " + x.currency,
      ),
      line(
        "Разница и ценность цикла",
        x.saving == null
          ? "Неполные данные"
          : money(x.saving) +
              " · " +
              (x.factor == null ? "—" : Number(x.factor).toFixed(2) + "×"),
      ),
    ]);
    const q = data.quality;
    const title =
      {
        today: "Сегодня",
        yesterday: "Вчера",
        "24h": "24 часа",
        "7d": "7 дней",
        "30d": "30 дней",
        "90d": "90 дней",
        month: "Этот месяц",
        previous: "Прошлый месяц",
        all: "Вся история",
      }[period] || period;
    const view = (ctx.settings.get("VIEW") || "brief").trim();
    const stale = q.sources === "stale";
    const estimate =
      s.api == null ? "Нет тарифа" : "≈ " + money(s.api).replace(".", ",");
    const partial = s.total !== s.priced;
    const head = stale
      ? "Данные устарели"
      : title + (prices === "current" ? " · текущие тарифы" : "");
    const combined = data.models.slice(0, 3).map((x) => {
      const label = short(x.name);
      return line(label, num(x.total).replace(".", ",") + " · " + cost(x));
    });
    const coverage =
      partial && s.coverage != null
        ? [
            line(
              "Цены известны",
              Number(s.coverage) > 0.9995
                ? ">99,9%"
                : (Number(s.coverage) * 100).toFixed(1).replace(".", ",") + "%",
            ),
          ]
        : [];
    /** @param {string} key */
    const providerName = (key) => (key === "?" ? "Не определён" : key);
    // Берём полные суммы провайдеров из API, а не сумму видимых моделей.
    // Служба передаёт не больше четырёх лидеров; остаток считаем до округления.
    const leaders = data.providers.slice(
      0,
      view !== "money" && view !== "full" && data.providers.length > 3 ? 2 : 4,
    );
    const restTotal =
      Number(s.total) - leaders.reduce((n, r) => n + r.total, 0);
    const providerRows = leaders.map((r) =>
      line(
        providerName(r.name),
        num(r.total).replace(".", ",") + " · " + cost(r),
      ),
    );
    if (restTotal > 0 && leaders.length) {
      const priced =
        Number(s.priced) - leaders.reduce((n, r) => n + r.priced, 0);
      const residual =
        Number(s.api) - leaders.reduce((n, r) => n + Number(r.api), 0);
      const api =
        priced > 0 && s.api != null
          ? String(Math.max(0, residual).toFixed(12))
          : null;
      providerRows.push(
        line(
          "Остальные",
          num(restTotal).replace(".", ",") +
            " · " +
            cost({ total: restTotal, priced, api }),
        ),
      );
    }
    const byProvider = {
      title: "Провайдеры · токены и API",
      rows: providerRows.length
        ? providerRows
        : [line("Провайдеры", "Нет данных")],
    };
    const chargeRows = [
      line("Без кеша", pair(s.uncached, s.api_uncached, s.priced_uncached)),
      line("Чтение кеша", pair(s.read, s.api_read, s.priced_read)),
      ...(Number(s.write) > 0
        ? [line("Запись кеша", pair(s.write, s.api_write, s.priced_write))]
        : []),
      line("Ответы", pair(s.output, s.api_output, s.priced_output)),
    ];
    if (view === "money")
      return {
        dataConfidence: "estimated",
        details: [
          {
            title: head,
            rows: [
              line("По тарифам API", estimate),
              line("Токены", num(s.total).replace(".", ",")),
              line(
                "Списания API",
                s.actual == null ? "Нет данных" : money(s.actual),
              ),
              ...coverage,
            ],
          },
          {
            title: "Из чего сложилась оценка",
            rows: chargeRows,
          },
          byProvider,
          ...(bill.length ? [{ title: "Подписки · за цикл", rows: bill }] : []),
        ],
      };
    if (view !== "full")
      return {
        dataConfidence: "estimated",
        details: [
          {
            title:
              head +
              (coverage.length ? " · цены для " + coverage[0].value : ""),
            rows: [
              line(
                "Токены · API",
                num(s.total).replace(".", ",") + " · " + estimate,
              ),
              line("Новые сессии / проекты", s.created + " / " + s.projects),
            ],
            ...(data.daily.length > 1
              ? {
                  chart: {
                    kind: /** @type {const} */ ("bars"),
                    title: q.time === "exact" ? "По дням" : "По дням · оценка",
                    unit: "tokens",
                    points,
                  },
                }
              : {}),
          },
          {
            title: "Модели · токены и API",
            rows: combined.length ? combined : [line("Модели", "Нет данных")],
          },
          byProvider,
        ],
      };
    return {
      dataConfidence: "estimated",
      details: [
        {
          title: "Токены · " + title.toLowerCase(),
          rows: [
            line("Всего", num(s.total).replace(".", ",")),
            line("По тарифам API", estimate),
            line("Вход / выход", num(s.input) + " / " + num(s.output)),
            line("Кеш: чтение / запись", num(s.read) + " / " + num(s.write)),
            line("Рассуждения", num(s.reasoning)),
          ],
        },
        {
          title: "Активность",
          rows: [
            line(
              "Новых сессий · в сутки",
              s.created + " · " + Number(s.sessions_daily).toFixed(2),
            ),
            line(
              "Проектов · в сутки",
              s.projects + " · " + Number(s.projects_daily).toFixed(2),
            ),
            line("Профилей / субагентов", s.profiles + " / " + s.subagents),
          ],
        },
        {
          title: "Экономика · USD",
          rows: [
            ...chargeRows,
            ...(s.actual == null
              ? []
              : [line("Списано по API", money(s.actual))]),
            ...bill,
          ],
        },
        byProvider,
        { title: "Модели · токены и оценка API", rows: top(data.models) },
        {
          title: "Токены по дням",
          rows: [
            line(
              "Распределение",
              q.time === "exact" ? "По отметкам" : "Приблизительно",
            ),
          ],
          chart: {
            kind: "bars",
            unit: "tokens",
            points,
          },
        },
        {
          title: "Данные",
          rows: [
            line(
              q.sources === "stale" ? "Данные устарели" : "Обновлено",
              data.updated.slice(0, 16).replace("T", " ") + " UTC",
            ),
            ...(data.profiles_found > 1
              ? [line("Всего профилей", data.profiles_found)]
              : []),
            ...(q.unknown_prices.length
              ? [line("* Без тарифа", q.unknown_prices.length + " мод.")]
              : []),
            line(
              "Покрытие ценами",
              s.coverage == null
                ? "—"
                : Number(s.coverage) < 1 && Number(s.coverage) > 0.9995
                  ? ">99.9%"
                  : (Number(s.coverage) * 100).toFixed(1) + "%",
            ),
          ],
        },
      ],
    };
  },
});
