// Реальный сервер и Chromium с временными БД. Отдельно — синтетическая матрица подписей JS.
import { chromium } from "playwright-core";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createInterface } from "node:readline";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { plugin } from "./provider.mjs";
import "../codexbar/hermes-analytics.js";

assert.equal(plugin.id, "hermes-analytics");
assert(!("defineProvider" in globalThis));
const dir = mkdtempSync("/tmp/ha-");
const state = dir + "/state",
  src = dir + "/synthetic";
for (const p of [src, state]) mkdirSync(p, { mode: 0o700 });
const db = new DatabaseSync(src + "/state.db");
db.exec(`CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, started_at REAL, model TEXT, billing_provider TEXT, input_tokens INTEGER, output_tokens INTEGER,cache_read_tokens INTEGER,cache_write_tokens INTEGER,api_call_count INTEGER);
INSERT INTO sessions VALUES('private-test','cli',unixepoch()-1,'future-xyz','vendor-test',1000000,400000,3000000,0,20);`);
db.close();
const cfg = {
  timezone: "UTC",
  interval: 45,
  period: "7d",
  language: "ru",
  subscriptions: [],
  catalog_days: 0,
  roots: [],
  projects: [],
  prices: [
    {
      model: "future-xyz",
      provider: "vendor-test",
      start: "2026-01-01",
      rates: ["2", "10", "0.1", null],
    },
  ],
};
writeFileSync(state + "/settings.json", JSON.stringify(cfg), { mode: 0o600 });
// Ключ только этой синтетической службы; HTTP не получает содержимое файла.
const token = randomBytes(32).toString("base64url");
writeFileSync(state + "/card", token, { mode: 0o600, flag: "wx" });
let child, url;
async function start() {
  child = spawn(
    "/target/debug/hermes-analytics",
    [
      "--state",
      state,
      "--root",
      src,
      "--feeds",
      "/rules.json",
      "--assets",
      "/work/dist",
      "--port",
      url ? new URL(url).port : "0",
    ],
    { stdio: ["ignore", "pipe", "inherit"] },
  );
  const lines = createInterface({ input: child.stdout });
  const res = await Promise.race([once(lines, "line"), once(child, "exit")]);
  assert.equal(typeof res[0], "string", "No local service");
  assert.match(res[0], /^http:\/\/127\.0\.0\.1:[1-9]\d{0,4}$/);
  assert.equal(new URL(res[0]).origin, res[0]);
  if (url) assert.equal(res[0], url);
  url = res[0];
  lines.close();
}
async function stop() {
  if (child && child.exitCode == null && child.signalCode == null) {
    const p = once(child, "exit");
    child.kill("SIGTERM");
    await p;
  }
}
const errors = [],
  external = [];
const browser = await chromium.launch();
try {
  await start();
  const page = await browser.newPage({
    viewport: { width: 1280, height: 840 },
  });
  page.setDefaultTimeout(7500);
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("request", (req) => {
    if (!req.url().startsWith(url + "/") && !req.url().startsWith("blob:"))
      external.push(new URL(req.url()).origin);
  });
  page.on("response", (res) => {
    if (res.status() >= 400 && res.status() !== 403 && res.status() !== 401)
      errors.push([new URL(res.url()).pathname, res.status()]);
  });
  const button = (name) =>
    page.getByRole("button", { name, exact: true }).first();
  await page.goto(url);
  await button("Доверять этому браузеру").click();
  // Linux без проверки владельца обязан отказать. Публичный ключ синтетического браузера — тестовая фикстура доверия.
  await page.getByRole("alert").waitFor();
  const pk = await page.evaluate(async () => {
    const keys = await new Promise((ok, err) => {
      const r = indexedDB.open("hermes-analytics", 1);
      r.onerror = () => err(r.error);
      r.onsuccess = () => {
        const t = r.result.transaction("identity");
        const g = t.objectStore("identity").get("browser");
        t.oncomplete = () => {
          ok(g.result);
          r.result.close();
        };
      };
    });
    if (keys.privateKey.extractable) throw Error("private key is extractable");
    return Array.from(
      new Uint8Array(await crypto.subtle.exportKey("raw", keys.publicKey)),
    );
  });
  const trust = new DatabaseSync(state + "/browser-trust.sqlite");
  assert.equal(trust.prepare("SELECT count(*) AS n FROM trusted").get().n, 0);
  trust
    .prepare("INSERT INTO trusted VALUES(?,?,?,unixepoch(),unixepoch())")
    .run("synthetic-device", url, Buffer.from(pk).toString("base64url"));
  trust.close();
  const summary = async (restarted = false) => {
    const response = page.waitForResponse((r) =>
      r.url().includes("/api/v1/overview?"),
    );
    await page.reload();
    const v = await (await response).json();
    assert.equal(v.summary.total, 4400000);
    assert.equal(v.summary.api, "6.3");
    if (restarted) {
      await button("vendor-test").waitFor();
      await page.getByRole("tab", { name: "Модели" }).click();
    }
    await page.getByText("future-xyz", { exact: true }).first().waitFor();
    return v;
  };
  const stats = await summary();
  console.log("real overview", stats.summary.total, stats.summary.api);
  await page.screenshot({ path: "test-results/rust.png" });
  await page.getByRole("tab", { name: "Провайдеры" }).click();
  await button("vendor-test").waitFor();
  await button("Потребление").click();
  await button("Весь период").waitFor();
  await button("Деньги").click();
  await button("Отчёты").click();
  await page.getByRole("table").waitFor();
  for (const name of [
    "Провайдеры",
    "Сессии",
    "Агенты",
    "Проекты",
    "Задачи",
    "По дням",
  ]) {
    const response = page.waitForResponse(
      (r) => r.url().includes("/api/v1/") && !r.url().includes("overview"),
    );
    await button(name).click();
    const r = await response;
    assert.equal(r.status(), 200);
    await page.getByRole("table").waitFor();
  }
  await button("Настройки").click();
  assert.equal(await page.locator("input:invalid").count(), 0);
  await button("Сохранить").click();
  await page.getByText("Настройки сохранены.", { exact: true }).waitFor();
  assert.equal(
    JSON.parse(readFileSync(state + "/settings.json", "utf8")).prices[0]
      .rates[3],
    null,
  );
  await stop();
  await start();
  await summary(true);
  console.log("service restart ok, key retained");
  const requests = [];
  function recordRequest(req) {
    const path = new URL(req.url()).pathname;
    if (!path.startsWith("/api/")) return;
    requests.push(path === "/api/v2/access/challenge"
      ? req.postDataJSON().purpose
      : `${req.method()} ${path}`);
  }
  const overviewResponse = (status) => page.waitForResponse(
    (r) => r.url().startsWith(url + "/api/v1/overview?") && r.status() === status,
  );
  // При первом чтении открытая вкладка сама входит и повторяет только GET.
  page.on("request", recordRequest);
  await stop();
  await start();
  const expired = overviewResponse(401), renewed = overviewResponse(200);
  await button("Обновить").click();
  await expired;
  assert.equal((await (await renewed).json()).summary.total, stats.summary.total);
  assert.deepEqual(requests, [
    "GET /api/v1/overview", "login", "POST /api/v2/access/finish", "GET /api/v1/overview",
  ]);
  console.log("expired overview GET, automatic sign-in and one retry: OK");
  await button("Настройки").click();
  await button("Отозвать").waitFor();
  const interval = page.getByLabel("Сбор, сек.");
  assert.equal(await interval.inputValue(), String(cfg.interval));
  await interval.fill("90");
  // Старая вкладка: первым после перезапуска уходит POST, а не безопасное чтение.
  requests.length = 0;
  await stop();
  await start();
  const rejected = page.waitForResponse(
    (r) => r.url() === url + "/api/v1/settings" && r.request().method() === "POST",
  );
  await button("Сохранить").click();
  assert.equal((await rejected).status(), 401);
  await page.locator(".gate [role=alert]").waitFor();
  assert.deepEqual(requests, ["POST /api/v1/settings"]);
  assert.equal(await page.locator("nav").count(), 0);
  assert(await button("Войти снова").isVisible(), "No sign-in after rejected write");
  assert.match(await page.getByRole("alert").innerText(), /не отправит их повторно/);
  assert.equal(await button("Доверять этому браузеру").count(), 0);
  await button("EN").click();
  await button("Sign in again").waitFor();
  assert.equal(await button("Trust this browser").count(), 0);
  await button("RU").click();
  const overview = overviewResponse(200);
  await button("Войти снова").click();
  await overview;
  assert.deepEqual(requests, [
    "POST /api/v1/settings", "login", "POST /api/v2/access/finish", "GET /api/v1/overview",
  ]);
  await button("Настройки").click();
  await interval.waitFor();
  assert.equal(await interval.inputValue(), String(cfg.interval));
  assert.equal(JSON.parse(readFileSync(state + "/settings.json", "utf8")).interval, cfg.interval);
  assert(requests.slice(4).every((request) => request.startsWith("GET ")));
  page.off("request", recordRequest);
  console.log("rejected settings POST, trusted sign-in without replay: OK");
  await button("EN").click();
  await button("Revoke").click();
  await button("Confirm revocation").click();
  await button("Trust this browser").waitFor();
  await page.reload();
  await button("Trust this browser").waitFor();
  assert.deepEqual(errors, []);
  assert.deepEqual(external, []);
  console.log(
    "trusted login, reports, settings, revoke, no external traffic: OK",
  );
  assert(readFileSync(state + "/card", "utf8") === token, "card changed");
  const ctx = {
    settings: {
      get: (k) => (k === "BASE_URL" ? url : k === "PERIOD" ? "7d" : null),
    },
    http: {
      getJSON: async (u) => {
        const endpoint = url + "/api/v1/codexbar?period=7d";
        assert(u === endpoint || u === endpoint + "&prices=reference");
        const r = await fetch(u, {
          redirect: "error",
          headers: { Authorization: "Bearer " + token },
        });
        assert.equal(r.status, 200);
        const json = await r.json();
        assert.deepEqual(
          json.daily.map((x) => [x.total, x.api]),
          stats.daily.map((x) => [x.total, x.api]),
        );
        return { json };
      },
    },
    fail: {
      providerUnavailable: () => new Error("offline"),
      parseFailure: (m) => new Error(m),
    },
  };
  for (const mode of ["brief", "money", "full"]) {
    const result = await plugin.fetchUsage({
      ...ctx,
      settings: { get: (k) => (k === "VIEW" ? mode : ctx.settings.get(k)) },
    });
    assert.equal(result.costUsage, undefined);
    assert(JSON.stringify(result).includes("vendor-test"));
    assert(JSON.stringify(result).includes("6,30"));
    if (mode === "full")
      assert(
        result.details.some((section) => section.chart?.points.length === 7),
      );
  }
  // Отдельная синтетическая проверка представления неизвестной, бесплатной и частичной ставки.
  const sample = (await ctx.http.getJSON(url + "/api/v1/codexbar?period=7d"))
    .json;
  Object.assign(sample.summary, {
    api_uncached: "1",
    priced_uncached: 100,
    api_read: null,
    priced_read: 0,
    api_output: "0",
    priced_output: sample.summary.output,
  });
  const writeCases = [
    [0, null, 0, undefined],
    [80, null, 0, "80 · —"],
    [80, "0", 80, "80 · ≈ 0,00 $"],
    [80, "0.25", 40, "80 · ≈ 0,25 $*"],
    [80, "0.50", 80, "80 · ≈ 0,50 $"],
  ];
  for (const view of ["money", "full"]) {
    for (const [write, api_write, priced_write, expected] of writeCases) {
      const summary = { ...sample.summary, write, api_write, priced_write };
      const response = await plugin.fetchUsage({
        ...ctx,
        settings: { get: (k) => (k === "VIEW" ? view : ctx.settings.get(k)) },
        http: { getJSON: async () => ({ json: { ...sample, summary } }) },
      });
      const rows = response.details.flatMap((x) => x.rows);
      const value = (label) => rows.find((r) => r.label === label)?.value;
      assert.match(value("Без кеша") ?? "", /1,00 \$\*/);
      assert.match(value("Чтение кеша") ?? "", /—/);
      assert.match(value("Ответы") ?? "", /0,00 \$$/);
      assert.equal(
        value("Запись кеша"),
        expected,
        `${view}: cache write ${priced_write}/${write}`,
      );
    }
    console.log(`${view}: ${writeCases.length} cache-write cases OK`);
  }
  await stop();
  await assert.rejects(plugin.fetchUsage(ctx), /offline/);
  console.log("card, totals, costs, series, offline: OK");
} finally {
  await stop();
  await browser.close();
}
