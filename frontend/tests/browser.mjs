import { chromium } from "playwright-core";
import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";
const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(2500);
  const errors = [],
    external = [],
    posts = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  // All responses here are synthetic, intercepted in-process; no server or private profile.
  let settings = {
    period: "7d",
    interval: 60,
    timezone: "UTC",
    language: "ru",
    catalog_days: 0,
    subscriptions: [],
    projects: [],
    roots: [],
    prices: [],
  };
  const sample = {
    total: 123456,
    api: "2.25",
    priced: 123456,
    uncached: 123456,
    read: 0,
    write: 0,
    output: 0,
    api_uncached: "2.25",
    api_read: null,
    api_output: null,
    api_write: null,
    calls: 3,
    sessions: 1,
    projects: 1,
    reasoning: 0,
    auxiliary: 0,
  };
  const model = {
    ...sample,
    name: "Synthetic-long-model-name-1234567",
    provider: "Synthetic",
    route: "trial",
    mode: "api",
    models: ["synthetic"],
    share: 1,
  };
  const origin = "http://127.0.0.1:53214";
  await page.route("**/*", async (r) => {
    const req = r.request(),
      url = new URL(req.url()),
      path = url.pathname;
    if (url.origin !== origin) {
      external.push(url.origin);
      return r.abort();
    }
    if (path === "/" || path.startsWith("/assets/"))
      return r.fulfill({
        body: await readFile("dist" + (path === "/" ? "/index.html" : path)),
        contentType:
          path === "/"
            ? "text/html"
            : path.endsWith(".css")
              ? "text/css"
              : "text/javascript",
      });
    if (req.method() === "POST") posts.push(path);
    const send = (json) => r.fulfill({ json });
    if (path.endsWith("/challenge"))
      return send({
        id: "i",
        challenge: "AAEC",
        phrase: req.postDataJSON().purpose === "enroll" ? "match this" : "",
      });
    if (path.endsWith("/finish"))
      return send({ token: "synthetic", deviceId: "browser", expiresIn: 90 });
    if (req.headers().authorization !== "Bearer synthetic")
      return r.fulfill({ status: 403 });
    if (path.endsWith("/devices"))
      return send({ items: [{ id: "browser", created: 1, last: 2 }] });
    if (path.endsWith("/revoke")) return send({ revoked: true });
    if (path.endsWith("/settings") && req.method() === "POST") {
      settings = req.postDataJSON();
      return send({ saved: true });
    }
    const q = url.searchParams,
      period = q.get("period") ?? "7d",
      days =
        period === "24h" ? 2 : period === "all" ? 800 : parseInt(period) || 1;
    const daily = Array.from({ length: days }, (_, i) => ({
      ...sample,
      date: new Date(Date.UTC(2025, 0, i + 1)).toISOString().slice(0, 10),
      ...(i === 1 ? { api: null, priced: 0 } : {}),
    }));
    const offset = Number(q.get("offset")),
      rows = path.endsWith("/daily")
        ? daily
        : Array.from({ length: 51 }, (_, i) => ({
            ...model,
            name: model.name + "-" + i,
          }));
    return send({
      schema: 1,
      updated: "2025-01-07T01:00:00Z",
      timezone: "UTC",
      period,
      summary: sample,
      quality: { sources: "exact", time: "exact" },
      daily,
      days: period === "24h" ? 1 : days,
      today: sample.total,
      today_cost: sample,
      month: sample.total,
      month_cost: sample,
      choices: { provider: ["Synthetic"], model: [model.name] },
      subscriptions: [],
      models: [model],
      providers: [{ ...model, name: "Synthetic" }],
      items: rows.slice(offset, offset + Number(q.get("limit") || 100)),
      count: rows.length,
      offset,
      settings,
      sources: [],
      audit: [],
    });
  });
  await page.goto(origin);
  const button = (name) => page.getByRole("button", { name, exact: true });
  await button("Доверять этому браузеру").waitFor();
  assert.deepEqual(posts, []);
  await button("Доверять этому браузеру").click();
  await page.getByText(model.name, { exact: true }).first().waitFor();
  const fits = async () => {
    const bad = await page
      .locator("body,main,table,td,th,button")
      .evaluateAll((nodes) =>
        nodes
          .filter((n) => n.clientWidth && n.scrollWidth > n.clientWidth + 2)
          .map((n) => [
            n.tagName,
            n.textContent.slice(0, 24),
            n.clientWidth,
            n.scrollWidth,
          ]),
      );
    assert.deepEqual(bad, []);
  };
  const widths = async () => {
    for (const width of [320, 390, 540, 640, 768, 920, 1280]) {
      await page.setViewportSize({ width, height: 760 });
      await fits();
    }
  };
  await widths();
  await page.screenshot({ path: "test-results/overview.png" });
  const selected = page.waitForRequest((r) => {
    const u = new URL(r.url());
    return (
      u.pathname.endsWith("/overview") &&
      u.searchParams.get("model") === model.name
    );
  });
  await button(model.name).click();
  const q = new URL((await selected).url()).searchParams;
  for (const key of ["route", "provider", "mode"])
    assert.equal(q.get(key), model[key]);
  await page.reload();
  await button(model.name).waitFor();
  const graph = await page.getByRole("slider").elementHandle();
  await page.getByRole("tab", { name: "Провайдеры" }).click();
  await button("Synthetic").waitFor();
  assert(await graph.evaluate((n) => n.isConnected));
  await graph.press("Home");
  await graph.press("ArrowRight");
  assert.match(await graph.getAttribute("aria-valuetext"), /Нет тарифа/);
  await button("Сменить тему").click();
  await page.reload();
  await button("Synthetic").waitFor();
  assert(
    await page.locator("html").evaluate((n) => n.classList.contains("dark")),
  );
  await widths();
  await page.getByLabel("Период", { exact: true }).selectOption("all");
  await page.locator(".plot i").nth(799).waitFor();
  await widths();
  await page.getByLabel("Период", { exact: true }).selectOption("7d");
  await page.locator(".plot i").nth(7).waitFor({ state: "detached" });
  await button("Потребление").click();
  await page.getByLabel("Период", { exact: true }).selectOption("24h");
  await page.locator("[data-day]").nth(1).waitFor();
  const averages = await page.locator(".stats").last().innerText();
  assert.match(averages, /В среднем за сутки[\s\S]*2,25[^]*Пик/);
  await page.getByLabel("Период", { exact: true }).selectOption("7d");
  await page.locator("[data-day]").nth(6).waitFor();
  const days = page.locator("[data-day]");
  await days.first().waitFor();
  assert.equal(await days.count(), 7);
  await days.nth(1).click();
  await days.nth(3).press("Enter");
  await page.locator('[data-date="2025-01-04"]').waitFor();
  await widths();
  await button("Весь период").click();
  await page.locator('[data-date="period"]').waitFor();
  await page.getByLabel("Период", { exact: true }).selectOption("90d");
  await page.getByLabel("Месяц", { exact: true }).selectOption("2025-01");
  assert.equal(await days.count(), 31);
  await days.first().click();
  await widths();
  await button("Деньги").click();
  await page.getByText("Подписки", { exact: true }).waitFor();
  await widths();
  await button("Отчёты").click();
  await page.getByRole("table").waitFor();
  await page.emulateMedia({ reducedMotion: "reduce" });
  await button("Раскрыть").first().click();
  await page.getByText("api_uncached", { exact: true }).first().waitFor();
  await widths();
  await page.setViewportSize({ width: 320, height: 760 });
  await page.screenshot({ path: "test-results/report.png" });
  assert(
    await page
      .locator("table")
      .evaluate(
        (t) =>
          t.getBoundingClientRect().right -
            t.querySelector("tbody td:last-child").getBoundingClientRect()
              .right <
          8,
      ),
    "Unused space after mobile columns",
  );
  await page.setViewportSize({ width: 1280, height: 840 });
  await button("Дальше").click();
  await page.getByText("51–51 / 51", { exact: true }).waitFor();
  await page.getByLabel("Сортировка").selectOption("api");
  await page.getByText("1–50 / 51", { exact: true }).waitFor();
  for (const name of [
    "Провайдеры",
    "Сессии",
    "Агенты",
    "Проекты",
    "Задачи",
    "По дням",
  ]) {
    await button(name).first().click();
    await page.getByRole("table").waitFor();
    await fits();
  }
  await button("Дальше").click();
  await page.getByText("51–90 / 90", { exact: true }).waitFor();
  const dl = page.waitForEvent("download");
  await button("CSV").click();
  assert.equal(
    (await readFile(await (await dl).path(), "utf8")).trim().split("\n").length,
    91,
  );
  await button("Фильтры").click();
  const provider = page.getByLabel("Провайдер", { exact: true });
  await provider.fill("New Vendor");
  await provider.press("Enter");
  await page.getByText("Провайдер: New Vendor", { exact: true }).waitFor();
  await page.getByText("1–50 / 90", { exact: true }).waitFor();
  await button("Настройки").click();
  await button("Добавить подписку").click();
  const field = (k) => page.locator(`[data-field="${k}"]`).first();
  assert.equal(await field("provider").inputValue(), "");
  for (const [k, v] of Object.entries({
    name: "Trial",
    provider: "New Vendor",
    model: "new-model",
    mode: "custom",
    fee: "100",
    start: "2025-01-01",
    next: "2025-02-01",
  }))
    await field(k).fill(v);
  await button("Сохранить").click();
  await page.getByText("Настройки сохранены.", { exact: true }).waitFor();
  assert.equal(settings.subscriptions[0].provider, "New Vendor");
  await widths();
  await button("EN").click();
  await button("Costs").waitFor();
  await button("Revoke").click();
  await button("Confirm revocation").click();
  await button("Trust this browser").waitFor();
  const before = posts.length;
  await page.reload();
  await button("Trust this browser").waitFor();
  assert.equal(posts.length, before);
  assert.deepEqual(errors, []);
  assert.deepEqual(external, []);
} finally {
  await browser.close();
}
