import { useEffect, useState } from "react";
import { useText } from "./ui";
import type { Access } from "./access";
export type T = ReturnType<typeof useText>;
export type Query = Record<string, string>;
export type Price = { api: string | null; priced: number };
export type Volume = Price & { total: number | null };
export const parts = ["uncached", "read", "write", "output"] as const;
type Part = (typeof parts)[number];
export type Row = Volume &
  Record<Part, number> &
  Record<`api_${Part}`, string | null> &
  Partial<Record<`priced_${Part}`, number>> & {
    date?: string;
    name?: string;
    provider?: string;
    mode?: string;
    route?: string;
    models?: string[];
    calls: number | null;
    sessions: number;
    projects: number;
    actual: string | null;
    estimate: string | null;
    tariffs?: string[];
    assumed_tier?: boolean;
    reasoning: number;
    auxiliary: number;
    span?: number;
    days?: number;
    input: number;
    cache_hit?: number;
  };
export type Bill = {
  name: string;
  start: string;
  next: string;
  fee: string;
  currency: string;
  total: number;
  coverage: number | null;
  api: string | null;
  saving: string | null;
  forecast: string | null;
  factor: number | null;
};
export type Overview = {
  summary: Row;
  updated: string | null;
  quality: {
    time: string;
    tokens: string;
    sources: string;
    project: string;
    unknown_prices?: string[];
  };
  period: string;
  timezone: string;
  days: number;
  daily: Row[];
  models: Row[];
  providers: Row[];
  today: number | null;
  month: number | null;
  today_cost: Price;
  month_cost: Price;
  previous?: Volume;
  subscriptions: Bill[];
  choices: Record<string, string[]>;
};
export function useRead<A>(api: Access, path: string, tick = 0) {
  const [attempt, retry] = useState(0);
  const [state, set] = useState<{ path: string; data?: A; failed?: boolean }>({
    path: "",
  });
  useEffect(() => {
    let current = true;
    api.read<A>(path).then(
      (data) => {
        if (current) set({ path, data });
      },
      () => {
        if (current) set({ path, failed: true });
      },
    );
    return () => {
      current = false;
    };
  }, [api, path, tick, attempt]);
  return {
    ...(state.path === path ? state : {}),
    retry: () => retry((n) => n + 1),
  };
}
export const identity = (row: Row) =>
  JSON.stringify([row.date, row.name, row.route, row.mode, row.provider]);
export const fmt = (n: number | null | undefined, t: T) =>
  n == null
    ? "—"
    : n.toLocaleString(t("ru-RU", "en-US"), { maximumFractionDigits: 2 });
export function usd(s: string | null | undefined, t: T) {
  if (s == null) return "—";
  const v = Number(s);
  return (
    (v !== 0 && Math.abs(v) < 0.01
      ? (v < 0 ? "−" : "") + t("<0,01", "<0.01")
      : v.toLocaleString(t("ru-RU", "en-US"), {
          minimumFractionDigits: 2,
          maximumFractionDigits: 2,
        })) + " $"
  );
}
export function price(v: Volume, t: T) {
  if (v.total == null) return "—";
  if (v.api == null) return v.total ? t("Нет тарифа", "No rate") : "—";
  return "≈ " + usd(v.api, t) + (v.priced < v.total ? " *" : "") + " · API";
}
export function pct(r: number | null | undefined, t: T) {
  if (r == null || !Number.isFinite(r)) return "—";
  if (r > 0 && r < 0.0001) return t("<0,01%", "<0.01%");
  if (r < 1 && r > 0.9999) return t(">99,99%", ">99.99%");
  return fmt(r * 100, t) + "%";
}
export function periods(t: T) {
  return {
    today: t("Сегодня", "Today"),
    yesterday: t("Вчера", "Yesterday"),
    "24h": t("24 часа", "24 hours"),
    "7d": t("7 дней", "7 days"),
    "30d": t("30 дней", "30 days"),
    "90d": t("90 дней", "90 days"),
    month: t("Этот месяц", "This month"),
    previous: t("Прошлый месяц", "Last month"),
    all: t("Вся история", "All time"),
  };
}
export const groups = {
  models: "model",
  providers: "provider",
  projects: "project",
  sessions: "logical",
  agents: "agent",
  tasks: "task",
  daily: "date",
} as const;
export type Group = keyof typeof groups;
export function labels(t: T): Query {
  return {
    models: t("Модели", "Models"),
    providers: t("Провайдеры", "Providers"),
    projects: t("Проекты", "Projects"),
    sessions: t("Сессии", "Sessions"),
    agents: t("Агенты", "Agents"),
    tasks: t("Задачи", "Tasks"),
    daily: t("По дням", "Daily"),
    model: t("Модель", "Model"),
    provider: t("Провайдер", "Provider"),
    project: t("Проект", "Project"),
    profile: t("Профиль", "Profile"),
    mode: t("Оплата", "Billing"),
    account: t("Аккаунт", "Account"),
    source: t("Источник", "Source"),
    family: t("Семейство", "Family"),
    vendor: t("Разработчик", "Vendor"),
    route: t("Маршрут", "Route"),
    task: t("Задача", "Task"),
    subscription: t("Подписка", "Subscription"),
    logical: t("Сессия", "Session"),
    agent: t("Агент", "Agent"),
    calls: t("Вызовы", "Calls"),
    total: t("Токены", "Tokens"),
    api: "API",
    name: t("Имя", "Name"),
    date: t("Дата", "Date"),
    input: t("Вход", "Input"),
    read: t("Чтение кеша", "Cache read"),
    write: t("Запись кеша", "Cache write"),
    uncached: t("Без кеша", "Uncached"),
    output: t("Ответы", "Output"),
    days: t("Дни", "Days"),
    span: t("Длительность, с", "Duration, s"),
    start: t("Начало", "Start"),
    last: t("Активность", "Last active"),
  };
}
